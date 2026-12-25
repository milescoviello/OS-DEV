#[allow(dead_code, non_camel_case_types, non_snake_case, non_upper_case_globals)]
#[rustfmt::skip]
mod bindings;
mod files;
mod machine;
mod memory;
mod session;
mod world;

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use session::{Plan, Session};
use testkit::Fold;
use world::World;

const USAGE: &str = "usage: playback record|check PLANS PROGRAMS RECORDING, playback compare PLANS OLD NEW [NAME...]";

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn program(directory: &Path, plan: &Plan) -> PathBuf {
    directory.join(&plan.name).with_extension("elf")
}

struct Player<'a> {
    plans: &'a Path,
}

impl Player<'_> {
    fn play(&self, program: &Path, plan: &Plan, session: u64, wanted: Option<usize>) -> String {
        const LONGEST: &str = "60";
        let own = std::env::current_exe().expect("the path of this program");
        let mut command = Command::new("timeout");
        command
            .arg(LONGEST)
            .arg(own)
            .arg("play")
            .arg(self.plans)
            .arg(program)
            .args([plan.name.clone(), session.to_string()]);
        command.args(wanted.map(|number| number.to_string()));
        let output = command.output().expect("the timeout command");
        if !output.status.success() {
            let error = String::from_utf8_lossy(&output.stderr);
            return format!("{}the session failed: {} {error}", String::from_utf8_lossy(&output.stdout), output.status);
        }
        String::from_utf8(output.stdout).expect("text")
    }

    fn hash(&self, directory: &Path, plan: &Plan) -> String {
        let hashes = (0..plan.sessions).map(|session| {
            let text = self.play(&program(directory, plan), plan, session, None);
            assert!(!text.contains("the session failed"), "{} in session {session}: {text}", plan.name);
            let mut fold = Fold::default();
            fold.bytes(text.as_bytes());
            format!("{:016x}", fold.value())
        });
        hashes.collect::<Vec<_>>().join(" ")
    }

    fn hashes(&self, directory: &Path, plans: &[Plan]) -> BTreeMap<String, String> {
        let next = AtomicUsize::new(0);
        let threads = std::thread::available_parallelism().map_or(1, usize::from).min(8);
        std::thread::scope(|scope| {
            let run = || {
                std::iter::from_fn(|| plans.get(next.fetch_add(1, Relaxed)))
                    .map(|plan| (plan.name.clone(), self.hash(directory, plan)))
                    .collect::<Vec<_>>()
            };
            let handles: Vec<_> = (0..threads).map(|_| scope.spawn(run)).collect();
            handles.into_iter().flat_map(|handle| handle.join().expect("all sessions to run")).collect()
        })
    }

    fn compare(&self, old: &Path, new: &Path, plan: &Plan) -> bool {
        for session in 0..plan.sessions {
            let [first, second] = [old, new].map(|directory| self.play(&program(directory, plan), plan, session, None));
            if first == second {
                continue;
            }
            let same = first.lines().zip(second.lines()).take_while(|(first, second)| first == second).count();
            println!("{}: session {session} differs from observation {same} on", plan.name);
            for (name, directory) in [("old", old), ("new", new)] {
                let text = self.play(&program(directory, plan), plan, session, Some(same));
                let path = std::env::temp_dir().join(format!("{}.{name}", plan.name));
                std::fs::write(&path, &text).expect("room for the difference");
                println!("  {} has {} lines: {}", name, text.lines().count(), path.display());
            }
            return false;
        }
        true
    }
}

fn play(plans: &Path, program: &Path, name: &str, session: &str, wanted: Option<&String>) -> ! {
    let plans = Plan::read_all(&read(plans));
    let plan = plans.iter().find(|plan| plan.name == name).expect("a plan");
    let session = Session::new(plan, session.parse().expect("a number"));
    let file = std::fs::read(program).unwrap_or_else(|error| panic!("{}: {error}", program.display()));
    machine::run(&file, World::new(session, wanted.map(|number| number.parse().expect("a number"))))
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [command, plans, rest @ ..] = &arguments[..] else { panic!("{USAGE}") };
    let plan_path = Path::new(plans);
    let player = Player { plans: plan_path };
    let plans = Plan::read_all(&read(plan_path));
    match (command.as_str(), rest) {
        ("play", [program, name, session, wanted @ ..]) => {
            play(plan_path, Path::new(program), name, session, wanted.first())
        }
        ("record", [directory, recording]) => {
            let mut text = String::new();
            for (name, hashes) in player.hashes(Path::new(directory), &plans) {
                let _ = writeln!(text, "{name}\t{hashes}");
            }
            std::fs::write(recording, text).expect("a place for the recording");
            ExitCode::SUCCESS
        }
        ("check", [directory, recording]) => {
            let recorded = read(Path::new(recording));
            let recorded: BTreeMap<_, _> = recorded.lines().filter_map(|line| line.split_once('\t')).collect();
            let hashes = player.hashes(Path::new(directory), &plans);
            let wrong: Vec<_> =
                hashes.iter().filter(|(name, hashes)| recorded.get(name.as_str()) != Some(&hashes.as_str())).collect();
            wrong.iter().for_each(|(name, _)| println!("FAIL: {name} does not behave as recorded"));
            if wrong.is_empty() && hashes.len() == recorded.len() {
                println!("PASS: {} programs behave as recorded", hashes.len());
                return ExitCode::SUCCESS;
            }
            ExitCode::FAILURE
        }
        ("compare", [old, new, names @ ..]) => {
            let is_wanted = |plan: &&Plan| names.is_empty() || names.contains(&plan.name);
            let results: Vec<_> = plans
                .iter()
                .filter(is_wanted)
                .map(|plan| player.compare(Path::new(old), Path::new(new), plan))
                .collect();
            println!(
                "{} of {} programs behave the same",
                results.iter().filter(|is_same| **is_same).count(),
                results.len()
            );
            if results.contains(&false) { ExitCode::FAILURE } else { ExitCode::SUCCESS }
        }
        _ => panic!("{USAGE}"),
    }
}
