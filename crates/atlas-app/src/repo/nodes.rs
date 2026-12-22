//! The open repository's nodes for the interface: [`NodeLookup`] for the
//! session (select) and [`NodePaths`] for the highlight and file commands
//! (#140, #142).
//! Built from the graph once it is ready and shared read-only.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use atlas_api::overview::{Overview, SymbolRow};
use atlas_api::{ApiError, ErrorCode, NodeId, NodeRef};
use atlas_graph::Graph;
use atlas_graph::memory::SYMBOL_BIT;

use crate::api::{FileEntry, NodePaths};
use crate::session::NodeLookup;

/// File edges resolve after the first city appears. Keep the current snapshot
/// separate from the lookup graph, which also holds the loaded symbol floors.
#[derive(Clone, Default)]
pub(super) struct LinkGraph {
    graph: Arc<RwLock<Option<Arc<Graph>>>>,
    blocks: Arc<RwLock<Option<super::lenses::BlockSource>>>,
}

impl LinkGraph {
    pub(super) fn publish(&self, graph: Arc<Graph>) {
        *self
            .graph
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(graph);
    }

    /// The layout and graph must come from the same scene revision. An
    /// edge update can publish the next graph before its plots are ready.
    pub(super) fn publish_blocks(
        &self,
        graph: &Arc<Graph>,
        input: &Arc<atlas_scene::from_graph::OwnedSceneInput>,
        custom: Option<&Arc<atlas_scene::CustomValues>>,
    ) {
        *self
            .blocks
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some(super::lenses::BlockSource {
                graph: graph.clone(),
                input: input.clone(),
                custom: custom.cloned(),
            });
    }

    fn snapshot(&self, fallback: &Arc<Graph>) -> Arc<Graph> {
        let current = self
            .graph
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(current.as_ref().unwrap_or(fallback))
    }
}

/// The graph of a ready index and the folder it describes.
pub struct RepoNodes {
    root: PathBuf,
    graph: Arc<Graph>,
    links: LinkGraph,
    /// Totals per container, computed on the first container overview
    /// (#139) and kept for this graph.
    totals: OnceLock<super::overview::containers::Aggregates>,
    /// The Git values the repository thread read last (#558).
    git: Option<super::windows::GitCell>,
}

impl RepoNodes {
    #[must_use]
    pub fn new(root: PathBuf, graph: Arc<Graph>) -> Self {
        RepoNodes {
            root,
            graph,
            links: LinkGraph::default(),
            totals: OnceLock::new(),
            git: None,
        }
    }

    pub(super) fn with_links(mut self, links: LinkGraph) -> Self {
        self.links = links;
        self
    }

    /// The same, ranking Git lenses with the values in `cell` (#558).
    #[must_use]
    pub fn with_git(mut self, cell: super::windows::GitCell) -> Self {
        self.git = Some(cell);
        self
    }

    fn node_ref(&self, id: atlas_core::NodeId) -> Option<NodeRef> {
        let g = &self.graph;
        let ix = g.ix(id)?;
        let path = g.path(ix);
        Some(NodeRef {
            id: NodeId::from(id),
            kind: g.kind(ix).into(),
            name: g.name(ix).to_owned(),
            // Paths are bytes (SDD 21); the interface gets a lossy form.
            path: (!path.is_empty()).then(|| String::from_utf8_lossy(path).into_owned()),
        })
    }

    /// The file that holds the symbol `id`: the nearest file up its parent
    /// chain. `None` for a structure node or an unknown id.
    #[must_use]
    pub fn file_of(&self, id: atlas_core::NodeId) -> Option<atlas_core::NodeId> {
        let g = &self.graph;
        let mut ix = g.ix(id).filter(|ix| ix & SYMBOL_BIT != 0)?;
        // Bounded: a parent chain never loops, but a corrupt one must not
        // hang the main thread.
        for _ in 0..64 {
            ix = g.parent(ix)?;
            if g.kind(ix) == atlas_core::NodeKind::File {
                return Some(g.id(ix));
            }
        }
        None
    }

    /// The file's path on disk, for a file node of this repository.
    #[must_use]
    pub fn file_path(&self, id: atlas_core::NodeId) -> Option<PathBuf> {
        let g = &self.graph;
        let ix = g.ix(id).filter(|ix| ix & SYMBOL_BIT == 0)?;
        if g.kind(ix) != atlas_core::NodeKind::File {
            return None;
        }
        Some(join(&self.root, g.path(ix)))
    }

    /// The files that parsed with errors, as (id, path) sorted by path
    /// (#136).
    #[must_use]
    pub fn parse_problems(&self) -> Vec<(atlas_core::NodeId, String)> {
        let g = &self.graph;
        let mut out: Vec<(atlas_core::NodeId, String)> = g
            .nodes()
            .filter(|&ix| {
                ix & SYMBOL_BIT == 0
                    && g.kind(ix) == atlas_core::NodeKind::File
                    && g.flags(ix).contains(atlas_core::NodeFlags::PARSE_ERRORS)
            })
            .map(|ix| (g.id(ix), String::from_utf8_lossy(g.path(ix)).into_owned()))
            .collect();
        out.sort_by(|a, b| a.1.cmp(&b.1));
        out
    }

    /// The overview of a file or symbol (#138).
    pub fn overview(&self, id: atlas_core::NodeId) -> Result<Overview, ApiError> {
        let g = &self.graph;
        if g.ix(id).is_some_and(|ix| {
            ix & SYMBOL_BIT == 0
                && matches!(
                    g.kind(ix),
                    atlas_core::NodeKind::Module
                        | atlas_core::NodeKind::Unit
                        | atlas_core::NodeKind::Region
                )
        }) {
            return super::overview::containers::container_overview(g, self.aggregates(), id);
        }
        super::overview::overview(g, &self.root, id)
    }

    fn aggregates(&self) -> &super::overview::containers::Aggregates {
        self.totals
            .get_or_init(|| super::overview::containers::Aggregates::build(&self.graph))
    }

    /// The facts about the whole repository (#139).
    #[must_use]
    pub fn repo_overview(&self) -> Overview {
        super::overview::containers::repo_overview(self.aggregates(), super::repo_name(&self.root))
    }

    /// The files below a container, ranked for a lens (#139), and how many
    /// there are.
    pub fn ranked_files(
        &self,
        id: Option<atlas_core::NodeId>,
        lens: atlas_api::LensId,
        block_map: bool,
    ) -> Result<(Vec<super::overview::containers::Ranked>, u32), ApiError> {
        let git = self.git.as_ref().and_then(super::windows::current);
        super::overview::containers::ranked_for_view(
            &self.links.snapshot(&self.graph),
            id,
            lens,
            git.as_deref().map(|g| &g.values),
            block_map,
        )
    }

    /// Every symbol of a file, in source order (#138).
    pub fn list_symbols(&self, id: atlas_core::NodeId) -> Result<Vec<SymbolRow>, ApiError> {
        super::overview::list_symbols(&self.graph, id)
    }

    /// A connection or tool query (#423) over this graph, reading the index
    /// store where the answer needs it (symbols, sites, unused). The store is
    /// opened read-only for the call, where the shell keeps it: the cache
    /// folder `ATLAS_CACHE_DIR` or the OS one names.
    pub fn link_query(
        &self,
        query: &super::queries::Query,
    ) -> Result<super::queries::Answer, ApiError> {
        let cache = atlas_graph::location::cache_root_from_env().ok();
        self.link_query_in(cache.as_deref(), query)
    }

    /// The History tab's data for `id` (#503), read from the index store
    /// under the cache folder `ATLAS_CACHE_DIR` or the OS one names.
    pub fn history(
        &self,
        id: atlas_core::NodeId,
    ) -> Result<atlas_api::history::HistoryInfo, ApiError> {
        let cache = atlas_graph::location::cache_root_from_env().ok();
        self.history_in(cache.as_deref(), id)
    }

    /// As [`RepoNodes::history`], with the index under `cache_root`.
    pub fn history_in(
        &self,
        cache_root: Option<&Path>,
        id: atlas_core::NodeId,
    ) -> Result<atlas_api::history::HistoryInfo, ApiError> {
        let index = cache_root
            .map(|c| {
                atlas_graph::location::index_path(&atlas_graph::location::repo_dir(c, &self.root))
            })
            .filter(|p| p.is_file())
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "the index cannot be read"))?;
        super::queries::retry_busy(|| {
            let store = atlas_graph::Store::open_read_only(&index).map_err(|e| {
                ApiError::new(
                    ErrorCode::Internal,
                    format!("the index cannot be read: {e}"),
                )
            })?;
            super::history::history_info(&self.graph, &store, id)
        })
    }

    /// The briefing and first tour of this repository (#367), from the index
    /// under the cache folder `ATLAS_CACHE_DIR` or the OS one names.
    pub fn briefing(&self) -> Result<atlas_api::briefing::Briefing, ApiError> {
        let cache = atlas_graph::location::cache_root_from_env().ok();
        self.briefing_in(cache.as_deref())
    }

    /// As [`RepoNodes::briefing`], with the index under the cache folder
    /// `cache_root`. Read from the store on every call, opened read-only, so
    /// connections and history written since the graph was loaded are in
    /// it; with no index file, from the graph in memory without history.
    /// Runs on the blocking pool, never on the driver or main thread.
    pub fn briefing_in(
        &self,
        cache_root: Option<&Path>,
    ) -> Result<atlas_api::briefing::Briefing, ApiError> {
        let index = cache_root.map(|c| {
            atlas_graph::location::index_path(&atlas_graph::location::repo_dir(c, &self.root))
        });
        let place = |id| self.node_ref(id);
        match index.as_deref() {
            Some(p) if p.is_file() => super::queries::retry_busy(|| {
                let store = atlas_graph::Store::open_read_only(p).map_err(internal)?;
                let b = atlas_index::briefing::briefing(&store).map_err(internal)?;
                Ok(super::briefing::to_api(&b, &place))
            }),
            _ => Ok(super::briefing::compute(
                &self.graph,
                &self.root,
                &atlas_index::briefing::HistoryInput::NotStored,
                &place,
            )),
        }
    }

    /// The path of this repository's first-open file in the cache folder.
    fn first_open_path(&self) -> Result<PathBuf, ApiError> {
        let cache = atlas_graph::location::cache_root_from_env().map_err(internal)?;
        Ok(super::briefing::first_open_path(&cache, &self.root))
    }

    /// What the user has seen of this repository's first open (#367).
    pub fn first_open(&self) -> Result<atlas_api::briefing::FirstOpen, ApiError> {
        Ok(super::briefing::read_first_open(&self.first_open_path()?))
    }

    /// Records what the user has seen of this repository's first open.
    pub fn set_first_open(&self, seen: &atlas_api::briefing::FirstOpen) -> Result<(), ApiError> {
        super::briefing::write_first_open(&self.first_open_path()?, seen)
    }

    /// The live file at the repository path `path`, if the graph has one.
    #[must_use]
    pub fn file_id_by_path(&self, path: &str) -> Option<atlas_core::NodeId> {
        let g = &self.graph;
        g.nodes()
            .find(|&ix| {
                ix & SYMBOL_BIT == 0
                    && g.is_live(ix)
                    && g.kind(ix) == atlas_core::NodeKind::File
                    && g.path(ix) == path.as_bytes()
            })
            .map(|ix| g.id(ix))
    }

    /// As [`RepoNodes::link_query`], with the index under the cache folder
    /// `cache_root` (`None`: answered without the store).
    pub fn link_query_in(
        &self,
        cache_root: Option<&Path>,
        query: &super::queries::Query,
    ) -> Result<super::queries::Answer, ApiError> {
        let index = cache_root.map(|c| {
            atlas_graph::location::index_path(&atlas_graph::location::repo_dir(c, &self.root))
        });
        let graph = self.links.snapshot(&self.graph);
        super::queries::run_on_index(&graph, index.as_deref(), query)
    }

    /// The file entry for a file node of this repository (#142).
    #[must_use]
    pub fn file(&self, id: atlas_core::NodeId) -> Option<FileEntry> {
        let g = &self.graph;
        let ix = g.ix(id).filter(|ix| ix & SYMBOL_BIT == 0)?;
        let kind = g.kind(ix);
        if kind != atlas_core::NodeKind::File {
            return None;
        }
        Some(FileEntry {
            path: join(&self.root, g.path(ix)),
            root: self.root.clone(),
            name: g.name(ix).to_owned(),
            asset: g.subkind(ix).file_kind(kind) == Some(atlas_core::FileKind::Asset),
        })
    }
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::Internal, e.to_string())
}

/// `root` joined with a repository path stored as bytes.
pub(super) fn join(root: &Path, rel: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        root.join(std::ffi::OsStr::from_bytes(rel))
    }
    #[cfg(not(unix))]
    {
        root.join(String::from_utf8_lossy(rel).as_ref())
    }
}

/// [`NodeLookup`] over the nodes of the ready index.
pub struct Lookup(pub Arc<RepoNodes>);

impl NodeLookup for Lookup {
    fn node(&self, id: &NodeId) -> Result<NodeRef, ApiError> {
        let core = id.parse()?;
        self.0
            .node_ref(core)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "no such node in this repository"))
    }

    fn file_of(&self, id: &NodeId) -> Result<Option<atlas_core::NodeId>, ApiError> {
        Ok(self.0.file_of(id.parse()?))
    }
}

/// [`NodePaths`] kept in Tauri's state from the first open on. Until the
/// first index is ready it knows no file.
#[derive(Default)]
pub struct SharedPaths(RwLock<Option<Arc<RepoNodes>>>);

impl SharedPaths {
    /// The nodes of the ready index; `notFound` until one is ready.
    fn nodes(&self) -> Result<Arc<RepoNodes>, ApiError> {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "the index is not ready"))
    }

    pub fn set(&self, nodes: Arc<RepoNodes>) {
        *self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(nodes);
    }
}

impl NodePaths for SharedPaths {
    fn file(&self, node: atlas_core::NodeId) -> Option<FileEntry> {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()?
            .file(node)
    }

    fn parse_problems(&self) -> Vec<(atlas_core::NodeId, String)> {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|n| n.parse_problems())
            .unwrap_or_default()
    }

    fn overview(&self, node: atlas_core::NodeId) -> Result<Overview, ApiError> {
        self.nodes()?.overview(node)
    }

    fn list_symbols(&self, file: atlas_core::NodeId) -> Result<Vec<SymbolRow>, ApiError> {
        self.nodes()?.list_symbols(file)
    }

    fn repo_overview(&self) -> Result<Overview, ApiError> {
        Ok(self.nodes()?.repo_overview())
    }

    fn ranked_files(
        &self,
        container: Option<atlas_core::NodeId>,
        lens: atlas_api::LensId,
        block_map: bool,
    ) -> Result<(Vec<crate::repo::overview::containers::Ranked>, u32), ApiError> {
        self.nodes()?.ranked_files(container, lens, block_map)
    }

    fn block_metrics(
        &self,
        ids: &[atlas_core::NodeId],
        lens: atlas_api::LensId,
        theme: atlas_api::Theme,
        facts: bool,
    ) -> Result<Vec<atlas_api::frame::NodeRow>, ApiError> {
        let nodes = self.nodes()?;
        let source = nodes
            .links
            .blocks
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "the map is not ready"))?;
        let git = nodes.git.as_ref().and_then(super::windows::current);
        if facts {
            Ok(source.filter_rows(ids, lens, git.as_deref()))
        } else {
            source.rows(ids, lens, theme, git.as_deref())
        }
    }

    fn link_query(
        &self,
        query: &super::queries::Query,
    ) -> Result<super::queries::Answer, ApiError> {
        self.nodes()?.link_query(query)
    }

    fn history(
        &self,
        node: atlas_core::NodeId,
    ) -> Result<atlas_api::history::HistoryInfo, ApiError> {
        self.nodes()?.history(node)
    }

    fn briefing(&self) -> Result<atlas_api::briefing::Briefing, ApiError> {
        self.nodes()?.briefing()
    }

    fn first_open(&self) -> Result<atlas_api::briefing::FirstOpen, ApiError> {
        self.nodes()?.first_open()
    }

    fn set_first_open(&self, seen: &atlas_api::briefing::FirstOpen) -> Result<(), ApiError> {
        self.nodes()?.set_first_open(seen)
    }
}
