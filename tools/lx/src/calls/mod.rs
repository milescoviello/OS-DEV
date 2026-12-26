mod clocks;
mod contested;
mod everyday;
mod interrupted;
mod names;
mod passed;
mod places;

use std::fs;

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
    fs::remove_dir_all(FOLDER).expect(FOLDER);
    report.finish()
}
