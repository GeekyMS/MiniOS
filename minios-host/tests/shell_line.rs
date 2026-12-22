//! The shell's line editing and parsing (D95, D100), run on the Mac: the
//! same file the shell is built from.
#[path = "../../user/shell/src/line.rs"]
mod line;

use line::{Commands, Disk, Editor, Key, Kind, Line, MAX_LINE, Plan, Problem, chosen, plan};

fn typed(keys: &[u8]) -> (Editor, Vec<Key>) {
    let mut e = Editor::new();
    let out = keys.iter().map(|&b| e.key(b)).collect();
    (e, out)
}

#[test]
fn printable_keys_are_kept_and_shown() {
    let (e, keys) = typed(b"ls mem:");
    assert_eq!(e.line(), b"ls mem:");
    assert!(
        keys.iter()
            .zip(b"ls mem:")
            .all(|(k, &b)| *k == Key::Show(b))
    );
}

#[test]
fn backspace_rubs_out_and_stops_at_the_start() {
    let (e, keys) = typed(b"ab\x7fc\x08\x08\x08\x08d");
    assert_eq!(e.line(), b"d");
    assert_eq!(keys[2], Key::Erase);
    // Nothing left to rub out: nothing happens, nothing is shown.
    assert_eq!(&keys[5..8], [Key::Erase, Key::Nothing, Key::Nothing]);
}

#[test]
fn enter_ends_the_line_once_whatever_the_terminal_sends() {
    for enter in [&b"\r"[..], b"\n", b"\r\n"] {
        let (_, keys) = typed(&[b"ls", enter].concat());
        let enters = keys.iter().filter(|k| **k == Key::Enter).count();
        assert_eq!(enters, 1, "{enter:?}");
    }
    let (_, keys) = typed(b"\n\n");
    assert_eq!(keys, [Key::Enter, Key::Enter], "two empty lines");
}

#[test]
fn ctrl_c_drops_and_wipes_the_line() {
    let (e, keys) = typed(b"secret\x03");
    assert_eq!(keys.last(), Some(&Key::Cancel));
    assert_eq!(e.line(), b"");
}

#[test]
fn lines_stop_at_their_limit() {
    let long = vec![b'x'; 500];
    let (e, keys) = typed(&long);
    assert_eq!(e.line().len(), MAX_LINE);
    assert_eq!(keys[MAX_LINE], Key::Nothing);
}

#[test]
fn control_codes_and_escape_sequences_never_reach_the_line() {
    // Clear screen, arrow keys, a function key, an Alt key, other controls.
    let (e, keys) = typed(b"a\x1b[2Jb\x1b[A\x1bOPc\x1b[15~d\x1bxe\x00\x07\x7f\xff\x80f");
    assert_eq!(e.line(), b"abcdf");
    assert!(
        keys.iter()
            .all(|k| !matches!(k, Key::Show(b) if !(b' '..=b'~').contains(b)))
    );
}

#[test]
fn random_keys_leave_only_printable_text_within_the_limit() {
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut e = Editor::new();
    for _ in 0..200_000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let key = e.key(x as u8);
        if let Key::Show(b) = key {
            assert!((b' '..=b'~').contains(&b));
        }
        assert!(e.line().len() <= MAX_LINE);
        assert!(e.line().iter().all(|b| (b' '..=b'~').contains(b)));
        if key == Key::Enter {
            e.clear();
        }
    }
}

const GIVEN: &[u8] = b"ls:folder cat:file ps:programs echo:text";

fn run<'a>(c: &Commands, line: &'a [u8]) -> Plan<'a> {
    match plan(c, line) {
        Ok(Line::Run(p)) => p,
        other => panic!("{other:?}"),
    }
}

#[test]
fn commands_come_from_the_kernel_in_ticket_order() {
    let c = Commands::parse(GIVEN);
    let list: Vec<_> = c.iter().collect();
    assert_eq!(
        list,
        [
            (&b"ls"[..], Kind::Folder),
            (b"cat", Kind::File),
            (b"ps", Kind::Programs),
            (b"echo", Kind::Text)
        ]
    );
    // Too many, or a kind it does not know: never more than it was told.
    let many = Commands::parse(b"a b c d e f g h i j k:folder x:weird");
    assert_eq!(many.count(), 8);
    let odd = Commands::parse(b"x:weird y z:");
    assert!(odd.iter().all(|(_, k)| k == Kind::Text));
    assert_eq!(Commands::parse(b"").count(), 0);
}

#[test]
fn a_command_names_one_folder_or_file_on_one_disk() {
    let c = Commands::parse(GIVEN);
    let ls = run(&c, b"  ls   mem:DOCS  ");
    assert_eq!((ls.command, ls.kind), (0, Kind::Folder));
    assert_eq!(ls.target, Some((Disk::Memory, &b"DOCS"[..])));
    assert_eq!(ls.text, b"mem:DOCS");
    let cat = run(&c, b"cat card:DOCS/NOTE.TXT");
    assert_eq!(cat.target, Some((Disk::Card, &b"DOCS/NOTE.TXT"[..])));
    assert_eq!(run(&c, b"ls card:").target, Some((Disk::Card, &b""[..])));

    assert_eq!(plan(&c, b"ls").err(), Some(Problem::NeedsPath));
    assert_eq!(plan(&c, b"cat mem:A mem:B").err(), Some(Problem::TooMany));
    assert_eq!(plan(&c, b"cat DOCS/NOTE.TXT").err(), Some(Problem::NoDisk));
    assert_eq!(plan(&c, b"ls usb:X").err(), Some(Problem::BadDisk(b"usb")));
    assert_eq!(plan(&c, b"sh").err(), Some(Problem::Unknown(b"sh")));
    assert_eq!(plan(&c, b"LS mem:").err(), Some(Problem::Unknown(b"LS")));
}

#[test]
fn text_commands_get_the_rest_of_the_line_and_no_path() {
    let c = Commands::parse(GIVEN);
    let echo = run(&c, b"echo  hello   there ");
    assert_eq!((echo.target, echo.text), (None, &b"hello   there"[..]));
    let ps = run(&c, b"ps mem:SECRET");
    assert_eq!(ps.target, None, "ps opens nothing, whatever is typed");
    assert_eq!(plan(&c, b"   "), Ok(Line::Empty));
    assert_eq!(plan(&c, b" help "), Ok(Line::Help));
}

#[test]
fn a_command_gets_its_print_ticket_and_only_what_its_line_names() {
    const PRINT: u64 = 0;
    const KEYBOARD: u64 = 1;
    const PROGRAMS: u64 = 2;
    for opened in 3..16 {
        let file = 1 << PRINT | 1 << opened;
        assert_eq!(
            chosen(Kind::File, PRINT, Some(opened), PROGRAMS),
            Some(file)
        );
        assert_eq!(
            chosen(Kind::Folder, PRINT, Some(opened), PROGRAMS),
            Some(file)
        );
        for kind in [Kind::Folder, Kind::File, Kind::Programs, Kind::Text] {
            let mask = chosen(kind, PRINT, Some(opened), PROGRAMS).unwrap();
            assert_eq!(mask & 1 << KEYBOARD, 0, "never the keyboard");
            assert!(mask.count_ones() <= 2);
        }
    }
    let programs = 1 << PRINT | 1 << PROGRAMS;
    assert_eq!(
        chosen(Kind::Programs, PRINT, None, PROGRAMS),
        Some(programs)
    );
    assert_eq!(chosen(Kind::Text, PRINT, Some(9), PROGRAMS), Some(1));
    // Nothing opened: nothing to start.
    assert_eq!(chosen(Kind::File, PRINT, None, PROGRAMS), None);
    assert_eq!(chosen(Kind::File, PRINT, Some(64), PROGRAMS), None);
}
