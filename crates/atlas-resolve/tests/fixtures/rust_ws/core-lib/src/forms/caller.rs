//! The calls of the call-form cases, on a receiver of unknown type.

pub fn forms(rec: Mystery) -> u32 {
    rec.tally();
    rec.gauge();
    rec.reading();
    rec.sample();
    rec.make().tally();
    tally();
    super::Meter::gauge()
}
