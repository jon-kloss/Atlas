//! What navigation knows of the laid-out city: [`NavWorld`], built on the
//! repository thread from the flat [`City`] arrays (nothing proportional to
//! the city runs on the main thread), and looked up every frame the camera
//! moves.
//!
//! The point lookup walks the layout's own containment, the way the city
//! is nested (SDD 4.3): regions, districts, modules, plots, each level
//! through its parent's contiguous child range. It never scans all plots.

use std::sync::Arc;

use atlas_core::NodeId;
use atlas_layout::City;
use atlas_layout::grid::Rect;
use atlas_layout::model::{Container, NONE};
use glam::DVec2;

/// One entry of the city by kind and index in its [`City`] array.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slot {
    Region(u32),
    District(u32),
    Module(u32),
    File(u32),
}

/// The entries of the city that hold a ground point, outermost first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hit {
    pub region: Option<u32>,
    pub district: Option<u32>,
    pub module: Option<u32>,
    pub file: Option<u32>,
}

/// The laid-out city for navigation.
#[derive(Debug)]
pub struct NavWorld {
    pub city: Arc<City>,
    /// Every region, district, module and file by node id.
    by_id: Vec<(NodeId, Slot)>,
    /// Annex rectangle to the container it extends, by annex id.
    owners: Vec<(NodeId, NodeId)>,
    /// District and region display names, by id.
    names: Vec<(NodeId, String)>,
    /// Districts that no region holds: the end of `districts`, which is
    /// ordered by parent index with `NONE` last.
    loose_districts: std::ops::Range<u32>,
}

/// The world rectangle of a cell rectangle: x east, y north, which is minus
/// the row (as the scene data has it).
#[must_use]
pub fn world_rect(r: Rect) -> (DVec2, DVec2) {
    let x0 = f64::from(r.col);
    let x1 = x0 + f64::from(r.w);
    let y1 = -f64::from(r.row);
    let y0 = y1 - f64::from(r.h);
    (DVec2::new(x0, y0), DVec2::new(x1, y1))
}

fn holds(r: Rect, col: f64, row: f64) -> bool {
    col >= f64::from(r.col)
        && row >= f64::from(r.row)
        && col < f64::from(r.col) + f64::from(r.w)
        && row < f64::from(r.row) + f64::from(r.h)
}

fn range(c: &Container) -> std::ops::Range<u32> {
    c.first_child..c.first_child + c.child_count
}

impl NavWorld {
    /// Indexes `city`. `annexes` maps annex rectangles to their container
    /// and `names` gives district and region names (`Placed::names`). Costs
    /// a sort of every node: build it off the main thread.
    #[must_use]
    pub fn new(
        city: Arc<City>,
        mut annexes: Vec<(NodeId, NodeId)>,
        mut names: Vec<(NodeId, String)>,
    ) -> NavWorld {
        let mut by_id = Vec::with_capacity(
            city.region_nodes.len()
                + city.district_nodes.len()
                + city.module_nodes.len()
                + city.building_nodes.len(),
        );
        let slots = |nodes: &[NodeId], f: fn(u32) -> Slot, out: &mut Vec<(NodeId, Slot)>| {
            out.extend(nodes.iter().enumerate().map(|(i, &n)| (n, f(i as u32))));
        };
        slots(&city.region_nodes, Slot::Region, &mut by_id);
        slots(&city.district_nodes, Slot::District, &mut by_id);
        slots(&city.module_nodes, Slot::Module, &mut by_id);
        slots(&city.building_nodes, Slot::File, &mut by_id);
        by_id.sort_unstable();
        annexes.sort_unstable();
        names.sort_unstable_by_key(|a| a.0);
        let first_loose = city
            .districts
            .iter()
            .position(|d| d.parent == NONE)
            .unwrap_or(city.districts.len()) as u32;
        NavWorld {
            loose_districts: first_loose..city.districts.len() as u32,
            city,
            by_id,
            owners: annexes,
            names,
        }
    }

    /// Number of files.
    #[must_use]
    pub fn file_count(&self) -> usize {
        self.city.buildings.len()
    }

    /// The entry with this node id.
    #[must_use]
    pub fn find(&self, id: NodeId) -> Option<Slot> {
        let i = self.by_id.binary_search_by_key(&id, |e| e.0).ok()?;
        Some(self.by_id[i].1)
    }

    /// The node id of an entry. For an annex rectangle, the container it
    /// extends.
    #[must_use]
    pub fn node(&self, slot: Slot) -> Option<NodeId> {
        let c = &self.city;
        let id = match slot {
            Slot::Region(i) => c.region_nodes.get(i as usize),
            Slot::District(i) => c.district_nodes.get(i as usize),
            Slot::Module(i) => c.module_nodes.get(i as usize),
            Slot::File(i) => c.building_nodes.get(i as usize),
        }
        .copied()?;
        Some(self.owner(id))
    }

    /// The container an annex rectangle extends, or `id` itself.
    #[must_use]
    pub fn owner(&self, id: NodeId) -> NodeId {
        self.owners
            .binary_search_by_key(&id, |e| e.0)
            .map_or(id, |i| self.owners[i].1)
    }

    /// The display name of a district or region, when the layout named it.
    #[must_use]
    pub fn name(&self, id: NodeId) -> Option<&str> {
        let i = self.names.binary_search_by_key(&id, |e| e.0).ok()?;
        Some(&self.names[i].1)
    }

    /// The cell rectangle of an entry: a container with its border, or a
    /// file's plot.
    #[must_use]
    pub fn rect(&self, slot: Slot) -> Option<Rect> {
        let c = &self.city;
        Some(match slot {
            Slot::Region(i) => c.regions.get(i as usize)?.rect,
            Slot::District(i) => c.districts.get(i as usize)?.rect,
            Slot::Module(i) => c.modules.get(i as usize)?.rect,
            Slot::File(i) => {
                let b = c.buildings.get(i as usize)?;
                let side = u32::from(b.bucket) + 1;
                Rect {
                    col: b.col,
                    row: b.row,
                    w: side,
                    h: side,
                }
            }
        })
    }

    /// The whole city, in cells.
    #[must_use]
    pub fn city_rect(&self) -> Rect {
        Rect {
            col: 0,
            row: 0,
            w: self.city.extent.0,
            h: self.city.extent.1,
        }
    }

    /// The entry and its containers, outermost first.
    #[must_use]
    pub fn chain(&self, slot: Slot) -> Hit {
        let c = &self.city;
        let parent =
            |v: &[Container], i: u32| v.get(i as usize).map(|x| x.parent).filter(|&p| p != NONE);
        let mut hit = Hit::default();
        let (mut module, mut district) = (None, None);
        match slot {
            Slot::File(i) => {
                hit.file = Some(i);
                module = c
                    .buildings
                    .get(i as usize)
                    .map(|b| b.module)
                    .filter(|&m| m != NONE);
            }
            Slot::Module(i) => module = Some(i),
            Slot::District(i) => district = Some(i),
            Slot::Region(i) => hit.region = Some(i),
        }
        if let Some(m) = module {
            hit.module = Some(m);
            district = parent(&c.modules, m);
        }
        if let Some(d) = district {
            hit.district = Some(d);
            hit.region = parent(&c.districts, d);
        }
        hit
    }

    /// What lies under the world point `p`: the containers whose rectangles
    /// hold it and the plot, if any. Cost grows with the children of the
    /// containers on the way down, never with the whole city.
    #[must_use]
    pub fn at(&self, p: DVec2) -> Hit {
        let c = &self.city;
        let (col, row) = (p.x, -p.y);
        let mut hit = Hit::default();
        if !(col.is_finite() && row.is_finite()) {
            return hit;
        }
        let find = |v: &[Container], r: std::ops::Range<u32>| {
            r.into_iter()
                .find(|&i| v.get(i as usize).is_some_and(|x| holds(x.rect, col, row)))
        };
        hit.region = find(&c.regions, 0..c.regions.len() as u32);
        let in_region = hit.region.map(|r| range(&c.regions[r as usize]));
        hit.district = in_region
            .and_then(|r| find(&c.districts, r))
            .or_else(|| find(&c.districts, self.loose_districts.clone()));
        if let Some(d) = hit.district {
            hit.region = c.districts[d as usize].parent.checked_ne(NONE);
            hit.module = find(&c.modules, range(&c.districts[d as usize]));
        }
        if let Some(m) = hit.module {
            hit.file = range(&c.modules[m as usize])
                .find(|&i| self.rect(Slot::File(i)).is_some_and(|r| holds(r, col, row)));
        }
        hit
    }

    /// The files whose plots meet the world rectangle `min..max`, found
    /// through the containers that meet it (#132): the cost grows with
    /// what lies in the rectangle, never with the whole city.
    #[must_use]
    pub fn files_in(&self, min: DVec2, max: DVec2) -> Vec<u32> {
        let c = &self.city;
        let meets = |r: Rect| {
            let (a, b) = world_rect(r);
            a.x <= max.x && b.x >= min.x && a.y <= max.y && b.y >= min.y
        };
        let mut districts: Vec<u32> = (0..c.regions.len() as u32)
            .filter(|&r| meets(c.regions[r as usize].rect))
            .flat_map(|r| range(&c.regions[r as usize]))
            .collect();
        districts.extend(self.loose_districts.clone());
        let mut out = Vec::new();
        for d in districts {
            let Some(dc) = c.districts.get(d as usize) else {
                continue;
            };
            if !meets(dc.rect) {
                continue;
            }
            for m in range(dc) {
                let Some(mc) = c.modules.get(m as usize) else {
                    continue;
                };
                if !meets(mc.rect) {
                    continue;
                }
                out.extend(range(mc).filter(|&f| self.rect(Slot::File(f)).is_some_and(&meets)));
            }
        }
        out
    }

    /// The file whose plot is nearest the world point `p` among the files
    /// of `hit`'s module, else of its district: what "the file under the
    /// centre" means when the centre is on a road.
    #[must_use]
    pub fn nearest_file(&self, p: DVec2, hit: &Hit) -> Option<u32> {
        if hit.file.is_some() {
            return hit.file;
        }
        let c = &self.city;
        let files: Box<dyn Iterator<Item = u32>> = match (hit.module, hit.district) {
            (Some(m), _) if c.modules[m as usize].child_count > 0 => {
                Box::new(range(&c.modules[m as usize]))
            }
            (_, Some(d)) => Box::new(
                range(&c.districts[d as usize]).flat_map(move |m| range(&c.modules[m as usize])),
            ),
            _ => return None,
        };
        files
            .filter_map(|i| {
                let (min, max) = world_rect(self.rect(Slot::File(i))?);
                let d = p.clamp(min, max).distance_squared(p);
                Some((d, i))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, i)| i)
    }
}

/// `Some(self)` unless it equals `none`.
trait CheckedNe: Sized {
    fn checked_ne(self, none: Self) -> Option<Self>;
}

impl CheckedNe for u32 {
    fn checked_ne(self, none: u32) -> Option<u32> {
        (self != none).then_some(self)
    }
}

#[cfg(test)]
pub(crate) mod fixture {
    //! A small laid-out city for the navigation tests: two districts, three
    //! modules, a few dozen files of mixed sizes, ids in fixed ranges.

    use super::*;
    use atlas_layout::grid::Bucket;
    use atlas_layout::model::{ContainerKind, ContainerRec, Layout, PlotRec};

    /// Ids: city 1, districts 10 and 11, modules 20 and 21 (in 10) and 22
    /// (in 11); files 100 to 139 in module 20 (plots of 2 cells), 140 to
    /// 179 in 21 (4 cells), 180 to 219 in 22 (3 cells).
    pub fn layout() -> Layout {
        let rect = |col, row, w, h| Rect { col, row, w, h };
        let c = |node: u64, kind, parent: Option<u64>, r| ContainerRec {
            node: NodeId(node),
            kind,
            parent: parent.map(NodeId),
            rect: r,
        };
        let containers = vec![
            c(1, ContainerKind::City, None, rect(0, 0, 400, 240)),
            c(10, ContainerKind::District, Some(1), rect(0, 0, 240, 240)),
            c(11, ContainerKind::District, Some(1), rect(242, 0, 158, 160)),
            c(20, ContainerKind::Module, Some(10), rect(1, 1, 118, 238)),
            c(21, ContainerKind::Module, Some(10), rect(120, 1, 119, 238)),
            c(22, ContainerKind::Module, Some(11), rect(243, 1, 156, 158)),
        ];
        let mut plots = Vec::new();
        let mut id = 100;
        // Five rows spread over each module's height.
        for (module, col0, step, row_step, side) in [
            (20u64, 10u32, 12u32, 45u32, 2u32),
            (21, 130, 14, 45, 4),
            (22, 250, 18, 30, 3),
        ] {
            for r in 0..5 {
                for k in 0..8 {
                    plots.push(PlotRec {
                        node: NodeId(id),
                        parent: NodeId(module),
                        col: col0 + k * step,
                        row: 10 + r * row_step,
                        bucket: Bucket((side - 1) as u8),
                    });
                    id += 1;
                }
            }
        }
        Layout::new((400, 240), containers, plots)
    }

    pub fn world() -> NavWorld {
        let city = City::from(&layout());
        NavWorld::new(
            Arc::new(city),
            Vec::new(),
            vec![(NodeId(10), "core".into()), (NodeId(11), "web".into())],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::world;
    use super::*;

    fn centre(r: Rect) -> DVec2 {
        let (a, b) = world_rect(r);
        (a + b) * 0.5
    }

    #[test]
    fn a_point_on_a_plot_names_every_container() {
        let w = world();
        for i in 0..w.file_count() as u32 {
            let slot = Slot::File(i);
            let hit = w.at(centre(w.rect(slot).unwrap()));
            assert_eq!(hit, w.chain(slot), "file {i}");
            assert!(hit.district.is_some() && hit.module.is_some());
        }
        let f = w.find(NodeId(100)).unwrap();
        let hit = w.at(centre(w.rect(f).unwrap()));
        assert_eq!(w.node(Slot::Module(hit.module.unwrap())), Some(NodeId(20)));
        assert_eq!(
            w.node(Slot::District(hit.district.unwrap())),
            Some(NodeId(10))
        );
        assert_eq!(w.name(NodeId(10)), Some("core"));
    }

    #[test]
    fn roads_and_outside() {
        let w = world();
        // Between plots of module 20: the module, no file.
        let hit = w.at(DVec2::new(1.5, -1.5));
        assert_eq!(hit.file, None);
        assert_eq!(w.node(Slot::Module(hit.module.unwrap())), Some(NodeId(20)));
        let near = w.nearest_file(DVec2::new(1.5, -1.5), &hit).unwrap();
        assert_eq!(w.node(Slot::File(near)), Some(NodeId(100)));
        // Past the city.
        assert_eq!(w.at(DVec2::new(-50.0, 10.0)), Hit::default());
        assert_eq!(w.at(DVec2::new(f64::NAN, 0.0)), Hit::default());
        // Below district 11, inside the city.
        assert_eq!(w.at(DVec2::new(300.0, -200.0)), Hit::default());
    }

    #[test]
    fn files_in_a_rectangle_are_found_through_their_containers() {
        let w = world();
        let all = w.files_in(DVec2::new(-1e6, -1e6), DVec2::new(1e6, 1e6));
        assert_eq!(all.len(), w.file_count());
        // Module 22's first row only: files 180 to 187 (row 10, 3 cells).
        let got: Vec<_> = w
            .files_in(DVec2::new(243.0, -12.0), DVec2::new(399.0, -11.0))
            .into_iter()
            .map(|f| w.node(Slot::File(f)).unwrap().0)
            .collect();
        assert_eq!(got, (180..188).collect::<Vec<_>>());
        assert!(
            w.files_in(DVec2::new(-50.0, 0.0), DVec2::new(-40.0, 10.0))
                .is_empty()
        );
    }

    #[test]
    fn find_and_rects() {
        let w = world();
        assert_eq!(w.find(NodeId(99_999)), None);
        let d = w.find(NodeId(11)).unwrap();
        assert!(matches!(d, Slot::District(_)));
        let (min, max) = world_rect(w.rect(d).unwrap());
        assert_eq!(
            (min, max),
            (DVec2::new(242.0, -160.0), DVec2::new(400.0, 0.0))
        );
        assert_eq!(w.chain(d).district, w.at(DVec2::new(250.0, -5.0)).district);
    }
}
