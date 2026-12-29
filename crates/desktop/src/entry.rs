use crate::apps::Installed;
use crate::text::{Line, Text};

fn lines_of_entry(text: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let lines = text.split(|&byte| byte == b'\n').map(<[u8]>::trim_ascii);
    let inside =
        lines.skip_while(|line| *line != b"[Desktop Entry]").skip(1).take_while(|line| !line.starts_with(b"["));
    inside.filter_map(|line| {
        let place = line.iter().position(|&byte| byte == b'=')?;
        Some((line[..place].trim_ascii_end(), line[place + 1..].trim_ascii_start()))
    })
}

/// Places for files and addresses stay empty, because nothing is opened with the program.
fn without_places(command: &[u8]) -> Text<255> {
    let mut out = Text::<255>::EMPTY;
    let mut bytes = command.iter();
    while let Some(&byte) = bytes.next() {
        match byte {
            b'%' => {
                if bytes.next() == Some(&b'%') {
                    out.add(b"%");
                }
            }
            _ => out.add(&[byte]),
        }
    }
    Text::new(out.get().trim_ascii_end())
}

pub fn parse(id: &[u8], text: &[u8]) -> Option<Installed> {
    let value = |name: &[u8]| lines_of_entry(text).find(|(known, _)| *known == name).map(|(_, value)| value);
    let is_true = |name| value(name) == Some(b"true");
    let is_seen = value(b"Type") == Some(b"Application") && !is_true(b"NoDisplay") && !is_true(b"Hidden");
    is_seen.then_some(())?;
    let command = without_places(value(b"Exec")?);
    (!command.is_empty()).then(|| Installed {
        id: Line::new(id),
        name: Line::new(value(b"Name").unwrap_or(id)),
        command,
        icon: Text::new(value(b"Icon").unwrap_or_default()),
        directory: Text::new(value(b"Path").unwrap_or_default()),
        needs: Text::new(value(b"TryExec").unwrap_or_default()),
        is_for_terminal: is_true(b"Terminal"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIMP: &[u8] = b"# a comment\n[Desktop Entry]\nVersion=1.0\nType=Application\nName=GIMP\nName[de]=GIMP\n\
        Exec = gimp-2.10 --as=100%% %U \nIcon=gimp\nTerminal=false\n[Desktop Action new]\nName=Another\nNoDisplay=true\n";

    #[test]
    fn an_entry_says_how_a_program_starts() {
        let gimp = parse(b"gimp", GIMP).unwrap();
        assert_eq!((gimp.name.get(), gimp.command.get()), (&b"GIMP"[..], &b"gimp-2.10 --as=100%"[..]));
        assert_eq!((gimp.icon.get(), gimp.is_for_terminal), (&b"gimp"[..], false));
    }

    #[test]
    fn what_wants_to_stay_hidden_is_left_out() {
        for line in ["NoDisplay=true", "Hidden=true", "Type=Link"] {
            let text = std::format!("[Desktop Entry]\n{line}\nType=Application\nName=x\nExec=x\n");
            assert!(parse(b"x", text.as_bytes()).is_none(), "{line}");
        }
        assert!(parse(b"x", b"[Desktop Entry]\nType=Application\nName=x\nExec=%U\n").is_none());
        assert!(parse(b"x", b"Type=Application\nExec=x\n").is_none());
    }
}
