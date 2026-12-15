//! The calls of the call-form cases, on a receiver of unknown type.

pub fn forms(rec: Mystery) -> u32 {
    rec.tally();
    rec.gauge();
    rec.reading();
    rec.sample();
    rec.len();
    rec.make().tally();
    tally();
    super::Meter::gauge()
}

pub fn typed(g: super::Gauge) -> usize {
    g.len()
}
