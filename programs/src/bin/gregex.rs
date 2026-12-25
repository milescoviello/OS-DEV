#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use js::{Engine, NoHost};
use ulib::Color::*;
use ulib::keys::{BACK, DELETE, ESCAPE, TAB};
use ulib::{clear, poll_key, print, set_color, sleep_ms};

const MOST_MATCHES: usize = 256;
const LONGEST_GROUPS: usize = 54;
const LONGEST_REPLACED: usize = 2047;

const MATCH: &str = "var o='',m,n=0;\
    if(re.global){while((m=re.exec(s))!=null){o+=m.index+' '+m[0].length;\
    for(var i=1;i<m.length;i++)o+='\\t'+(m[i]==null?'':m[i]);o+='\\n';n++;\
    if(m[0].length==0)re.lastIndex++;if(n>256)break;}}\
    else{m=re.exec(s);if(m!=null){o+=m.index+' '+m[0].length;\
    for(var i=1;i<m.length;i++)o+='\\t'+(m[i]==null?'':m[i]);o+='\\n';}}\
    print(o.length?('OK\\n'+o):'NONE');";

struct Match {
    start: usize,
    len: usize,
    groups: String,
}

struct Field {
    label: &'static str,
    text: String,
    longest: usize,
}

#[derive(Default)]
struct Answer {
    matches: Vec<Match>,
    status: String,
    replaced: Option<String>,
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn run_script(pattern: &str, flags: &str, subject: &str, action: &str) -> String {
    const MEMORY: usize = 16 << 20;
    const LONGEST_OUTPUT: usize = 16_382;
    let [pattern, flags, subject] = [pattern, flags, subject].map(quoted);
    let script =
        format!("try{{var re=new RegExp({pattern},{flags});var s={subject};{action}}}catch(e){{print('ERR '+e);}}");
    let output = Engine::new(NoHost, MEMORY).run(script.as_bytes(), LONGEST_OUTPUT).output;
    output.into_iter().map(char::from).collect()
}

fn parse_match(line: &str) -> Option<Match> {
    let (place, groups) = line.split_once('\t').map_or((line, None), |(place, groups)| (place, Some(groups)));
    let (start, len) = place.split_once(' ')?;
    let groups = groups.map_or_else(String::new, |groups| format!("\t{groups}").replace('\t', " "));
    Some(Match {
        start: start.parse().ok()?,
        len: len.parse().ok()?,
        groups: groups.chars().take(LONGEST_GROUPS).collect(),
    })
}

fn answer([pattern, flags, subject, replacement]: [&str; 4]) -> Answer {
    let with_status = |status: String| Answer { status, ..Answer::default() };
    if pattern.is_empty() {
        return with_status("enter a pattern".into());
    }
    let replaced = (!replacement.is_empty()).then(|| {
        let action = format!("print('R'+s.replace(re,{}));", quoted(replacement));
        let output = run_script(pattern, flags, subject, &action);
        let text = output.strip_prefix('R')?;
        Some(text.strip_suffix('\n').unwrap_or(text).chars().take(LONGEST_REPLACED).collect())
    });
    let output = run_script(pattern, flags, subject, MATCH);
    let answer = if output.starts_with("NONE") {
        with_status("no match".into())
    } else if let Some(error) = output.strip_prefix("ERR ") {
        with_status(format!("error: {error}"))
    } else if let Some(lines) = output.strip_prefix("OK\n") {
        let matches: Vec<Match> = lines.lines().filter_map(parse_match).take(MOST_MATCHES).collect();
        let word = if matches.len() == 1 { "match" } else { "matches" };
        Answer { status: format!("{} {word}", matches.len()), matches, replaced: None }
    } else {
        with_status("engine error".into())
    };
    Answer { replaced: replaced.flatten(), ..answer }
}

fn show_matches(subject: &str, matches: &[Match]) {
    const MOST_SHOWN: usize = 11;
    for Match { start, len, groups } in matches.iter().take(MOST_SHOWN) {
        print!(in Grey, "  @{start} ");
        print!(in Yellow, "{}", subject.get(*start..subject.len().min(start + len)).unwrap_or_default());
        if *len == 0 {
            print!(in Grey, "(empty)");
        }
        if !groups.is_empty() {
            print!(in Blue, "   groups:{groups}");
        }
        print!(in Green, "\n");
    }
    if matches.len() > MOST_SHOWN {
        print!(in Grey, "  ... {} more\n", matches.len() - MOST_SHOWN);
        set_color(Green);
    }
}

fn show(fields: &[Field; 4], current: usize, answer: &Answer) {
    clear();
    print!(in Cyan, " regex ");
    print!(in Grey, " (Tab switches field, Esc quits)\n\n");
    for (index, field) in fields.iter().enumerate() {
        let is_current = index == current;
        set_color(if is_current { Yellow } else { Grey });
        print!("{}", field.label);
        set_color(if is_current { White } else { Orange });
        print!("{}", field.text);
        if is_current {
            print!(in Cyan, "_");
        }
        print!(in Green, "\n");
    }
    print!("\n");
    set_color(match answer.matches.len() {
        _ if answer.status.starts_with("error:") => Red,
        0 => Grey,
        _ => Teal,
    });
    print!(" {}\n\n", answer.status);
    set_color(Green);
    let subject = &fields[2].text;
    if !subject.is_empty() {
        print!(in Grey, " match: ");
        for (at, character) in subject.chars().enumerate() {
            let is_hit = answer.matches.iter().any(|found| (found.start..found.start + found.len).contains(&at));
            set_color(if is_hit { Yellow } else { Orange });
            print!("{character}");
        }
        print!(in Green, "\n\n");
    }
    show_matches(subject, &answer.matches);
    if let Some(replaced) = &answer.replaced {
        print!(in Grey, "\n replaced: ");
        print!(in Violet, "{replaced}");
        print!(in Green, "\n");
    }
}

fn run() {
    let mut fields = [
        Field { label: "pattern: ", text: "\\w+".into(), longest: 127 },
        Field { label: "flags:   ", text: "g".into(), longest: 7 },
        Field { label: "subject: ", text: "the OS-DEV regex engine, reused from js.c".into(), longest: 255 },
        Field { label: "replace: ", text: String::new(), longest: 255 },
    ];
    let mut current = 0;
    let mut result = answer(fields.each_ref().map(|field| &*field.text));
    show(&fields, current, &result);
    loop {
        let Some(key) = poll_key() else {
            sleep_ms(15);
            continue;
        };
        let field = &mut fields[current];
        match key {
            ESCAPE => return clear(),
            TAB => current = (current + 1) % fields.len(),
            _ => {
                match key {
                    BACK | DELETE => _ = field.text.pop(),
                    b' '..=b'~' if field.text.len() < field.longest => field.text.push(key.into()),
                    _ => {}
                }
                result = answer(fields.each_ref().map(|field| &*field.text));
            }
        }
        show(&fields, current, &result);
    }
}

ulib::main!(run);
