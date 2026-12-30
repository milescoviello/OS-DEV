mod clocks;
mod contested;
mod edges;
mod everyday;
mod filters;
mod interrupted;
mod names;
mod newer;
mod older;
mod passed;
mod places;
mod refusals;

use std::fs;

pub use edges::lxedges;
pub use filters::lxfilter;

use crate::report::Report;

const FOLDER: &str = "/tmp/lxcalls";
const FILE: &str = "/tmp/lxcalls/file";

pub fn lxcalls(_: &[String]) -> i32 {
    let mut report = Report::new("LXCALLS");
    fs::create_dir_all(FOLDER).expect(FOLDER);
    names::check(&mut report);
    interrupted::check(&mut report);
    places::check(&mut report);
    everyday::check(&mut report);
    contested::check(&mut report);
    passed::check(&mut report);
    clocks::check(&mut report);
    newer::check(&mut report);
    older::check(&mut report);
    refusals::check(&mut report);
    fs::remove_dir_all(FOLDER).expect(FOLDER);
    report.finish()
}
