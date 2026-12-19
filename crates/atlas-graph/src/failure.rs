//! File-local error evidence, independent of the optional parse cache.

use atlas_core::failure::{ErrorFact, ErrorKind};
use atlas_core::{NodeId, Result};
use rusqlite::params;

use crate::{Store, WriteTx, db_err};

impl WriteTx<'_> {
    pub(crate) fn clear_error_facts_num(&self, file: i64) -> Result<()> {
        self.tx
            .prepare_cached("DELETE FROM error_fact WHERE file = ?1")
            .and_then(|mut s| s.execute([file]))
            .map_err(db_err)?;
        Ok(())
    }

    /// Replace even an empty set after a body-only edit. Write after the
    /// symbol rows, in the same transaction.
    pub fn replace_error_facts(&mut self, file: NodeId, facts: &[ErrorFact<NodeId>]) -> Result<()> {
        let file = self.num(file, "error file")?;
        self.clear_error_facts_num(file)?;
        if facts.is_empty() {
            return Ok(());
        }
        let mut insert = self
            .tx
            .prepare_cached(
                "INSERT INTO error_fact (file, site, kind, symbol, function_start, line, \
             evidence_start, evidence_end, handler) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            )
            .map_err(db_err)?;
        for f in facts {
            let symbol = f.symbol.map(|s| self.num(s, "error symbol")).transpose()?;
            insert
                .execute(params![
                    file,
                    f.site,
                    f.kind.value(),
                    symbol,
                    f.function,
                    f.line,
                    f.evidence.0,
                    f.evidence.1,
                    f.handler,
                ])
                .map_err(db_err)?;
        }
        Ok(())
    }
}

impl Store {
    /// All facts in source order, including sites outside a named symbol.
    pub fn error_facts(&self, file: NodeId) -> Result<Vec<ErrorFact<NodeId>>> {
        let mut query = self
            .conn
            .prepare_cached(
                "SELECT f.site, f.kind, s.hash, f.function_start, f.line, \
             f.evidence_start, f.evidence_end, f.handler \
             FROM error_fact f LEFT JOIN node s ON s.id = f.symbol \
             WHERE f.file = (SELECT id FROM node WHERE hash = ?1) ORDER BY f.site, f.kind",
            )
            .map_err(db_err)?;
        let mut rows = query.query([file.as_i64()]).map_err(db_err)?;
        let mut facts = Vec::new();
        while let Some(row) = rows.next().map_err(db_err)? {
            facts.push(ErrorFact {
                site: row.get(0).map_err(db_err)?,
                kind: ErrorKind::try_from(row.get::<_, u8>(1).map_err(db_err)?)?,
                symbol: row
                    .get::<_, Option<i64>>(2)
                    .map_err(db_err)?
                    .map(NodeId::from_i64),
                function: row.get(3).map_err(db_err)?,
                line: row.get(4).map_err(db_err)?,
                evidence: (row.get(5).map_err(db_err)?, row.get(6).map_err(db_err)?),
                handler: row.get(7).map_err(db_err)?,
            });
        }
        Ok(facts)
    }
}
