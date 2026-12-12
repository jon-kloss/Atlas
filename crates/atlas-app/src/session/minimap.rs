//! The city's outline for the minimap (#134): one rectangle per district,
//! or per region when the project has regions (more than 24 units, SDD
//! 4.1). Built on request from the published layout, on the blocking pool,
//! never on the main thread.

use std::sync::{Arc, Mutex};

use atlas_api::frame::{MinimapMeta, RectRow};
use atlas_layout::City;
use atlas_layout::grid::Rect;

/// Most rows a frame holds. Over it, the smallest rows are left out.
pub const MAX_ROWS: usize = 2000;

/// The laid-out city and the `layoutGeneration` it was published with. Set
/// by the main thread, read by `get_minimap`.
#[derive(Clone, Debug)]
pub struct MinimapSource {
    pub city: Arc<City>,
    pub generation: u32,
}

/// Shared between the session (writer) and the command wrappers (readers).
#[derive(Clone, Debug, Default)]
pub struct MinimapSlot(Arc<Mutex<Option<MinimapSource>>>);

impl MinimapSlot {
    pub fn set(&self, source: Option<MinimapSource>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = source;
    }

    pub fn get(&self) -> Option<MinimapSource> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// The rows for `city`. Regions when it has any, else districts; over
/// [`MAX_ROWS`] districts, those of a region are replaced by the region
/// (merged into their parent), and failing that the smallest are left out
/// (`simplified`). Positions are cells east and north of the south-west
/// corner of the bounds.
#[must_use]
pub fn build(city: &City, generation: u32) -> (MinimapMeta, Vec<RectRow>) {
    let (w, h) = city.extent;
    let height = f64::from(h);
    let mut meta = MinimapMeta {
        bounds: [0.0, -height, f64::from(w), 0.0],
        count: 0,
        generation,
        regions: !city.regions.is_empty(),
        simplified: false,
    };
    let row = |r: Rect, category: usize, kind: u8| RectRow {
        x: r.col as f32,
        y: (height - f64::from(r.row) - f64::from(r.h)) as f32,
        w: r.w as f32,
        h: r.h as f32,
        category: (category % usize::from(u16::MAX)) as u16,
        kind,
    };
    let mut rows: Vec<RectRow> = if meta.regions {
        city.regions
            .iter()
            .enumerate()
            .map(|(i, c)| row(c.rect, i, 0))
            .collect()
    } else {
        city.districts
            .iter()
            .enumerate()
            .map(|(i, c)| row(c.rect, i, 1))
            .collect()
    };
    if rows.len() > MAX_ROWS {
        // Keep the largest by area; ties by position, so the result is
        // deterministic.
        rows.sort_by(|a, b| {
            (b.w * b.h)
                .total_cmp(&(a.w * a.h))
                .then(a.x.total_cmp(&b.x))
                .then(a.y.total_cmp(&b.y))
        });
        rows.truncate(MAX_ROWS);
        meta.simplified = true;
    }
    meta.count = rows.len() as u32;
    (meta, rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_layout::model::{Container, NONE};

    fn container(col: u32, row: u32, w: u32, h: u32) -> Container {
        Container {
            rect: Rect { col, row, w, h },
            parent: NONE,
            first_child: 0,
            child_count: 0,
        }
    }

    fn city(regions: usize, districts: usize) -> City {
        City {
            extent: (200, 100),
            regions: (0..regions)
                .map(|i| container(i as u32 * 10, 0, 10, 100))
                .collect(),
            districts: (0..districts)
                .map(|i| container(i as u32 % 200, 0, 1 + (i as u32 % 7), 5))
                .collect(),
            ..City::default()
        }
    }

    #[test]
    fn three_units_give_one_row_per_district() {
        let (meta, rows) = build(&city(0, 3), 4);
        assert_eq!((meta.count, rows.len(), meta.generation), (3, 3, 4));
        assert!(!meta.regions && !meta.simplified);
        assert_eq!(meta.bounds, [0.0, -100.0, 200.0, 0.0]);
        assert!(rows.iter().all(|r| r.kind == 1));
        assert_eq!(rows[2].category, 2);
    }

    #[test]
    fn regions_replace_districts_when_the_city_has_them() {
        let (meta, rows) = build(&city(30, 90), 1);
        assert_eq!(rows.len(), 30);
        assert!(meta.regions && rows.iter().all(|r| r.kind == 0));
    }

    #[test]
    fn rows_are_south_up_relative_to_the_bounds() {
        let mut c = city(0, 0);
        c.districts.push(container(10, 20, 30, 40));
        let (_, rows) = build(&c, 0);
        // Row 20 counted from the north, 40 tall: its south edge is 40 cells
        // north of the south edge of the city.
        assert_eq!(
            (rows[0].x, rows[0].y, rows[0].w, rows[0].h),
            (10.0, 40.0, 30.0, 40.0)
        );
    }

    #[test]
    fn over_the_cap_the_smallest_rows_are_left_out() {
        let (meta, rows) = build(&city(0, MAX_ROWS + 500), 0);
        assert_eq!(rows.len(), MAX_ROWS);
        assert!(meta.simplified && meta.count as usize == MAX_ROWS);
        let (_, again) = build(&city(0, MAX_ROWS + 500), 0);
        assert_eq!(rows, again, "deterministic");
        let min = rows.iter().map(|r| r.w * r.h).fold(f32::MAX, f32::min);
        assert!(min >= 5.0 * 2.0);
    }

    #[test]
    fn an_empty_city_has_no_rows() {
        let (meta, rows) = build(&City::default(), 0);
        assert!(rows.is_empty() && meta.count == 0);
    }
}
