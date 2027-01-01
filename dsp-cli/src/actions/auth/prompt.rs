use std::io::{BufRead, Write};

use crate::config::SHORTCUTS;
use crate::diagnostic::Diagnostic;
use crate::util::text::sanitise_and_cap;

pub(super) fn ask_server(input: &mut dyn BufRead, out: &mut dyn Write) -> Result<String, Diagnostic> {
    for (i, (name, url)) in SHORTCUTS.iter().enumerate() {
        writeln!(out, "  {}  {name:<8}  {url}", i + 1)?;
    }
    loop {
        let answer = ask("Server (number, name or URL): ", input, out)?;
        if let Some(server) = parse_server(&answer) {
            return Ok(server);
        }
        writeln!(out, "Enter a number or name from the list, or a full URL.")?;
    }
}

fn parse_server(answer: &str) -> Option<String> {
    if answer.contains("://") {
        return Some(answer.to_string());
    }
    let position = answer.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
    SHORTCUTS
        .iter()
        .enumerate()
        .find(|(i, (name, _))| Some(*i) == position || name.eq_ignore_ascii_case(answer))
        .map(|(_, (name, _))| name.to_string())
}

pub(super) fn ask_user(
    remembered: Option<&str>,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> Result<String, Diagnostic> {
    let prompt = match remembered {
        Some(user) => format!("User (email, username or IRI) [{}]: ", sanitise_and_cap(user)),
        None => "User (email, username or IRI): ".to_string(),
    };
    loop {
        let answer = ask(&prompt, input, out)?;
        match (answer.is_empty(), remembered) {
            (false, _) => return Ok(answer),
            (true, Some(user)) => return Ok(user.to_string()),
            (true, None) => {}
        }
    }
}

fn ask(prompt: &str, input: &mut dyn BufRead, out: &mut dyn Write) -> Result<String, Diagnostic> {
    write!(out, "{prompt}")?;
    out.flush()?;
    let mut line = String::new();
    if input.read_line(&mut line)? == 0 {
        return Err(Diagnostic::Usage("login cancelled: the input ended before an answer".into()));
    }
    Ok(line.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::{ask_server, ask_user};
    use crate::diagnostic::Diagnostic;

    fn server(typed: &str) -> (Result<String, Diagnostic>, String) {
        let mut out = Vec::new();
        let answer = ask_server(&mut typed.as_bytes(), &mut out);
        (answer, String::from_utf8(out).unwrap())
    }

    fn user(remembered: Option<&str>, typed: &str) -> (Result<String, Diagnostic>, String) {
        let mut out = Vec::new();
        let answer = ask_user(remembered, &mut typed.as_bytes(), &mut out);
        (answer, String::from_utf8(out).unwrap())
    }

    #[test]
    fn server_list_shows_number_name_and_url() {
        let (_, shown) = server("1\n");
        for part in [
            "1",
            "prod",
            "https://api.dasch.swiss",
            "3",
            "dev",
            "https://api.dev.dasch.swiss",
        ] {
            assert!(shown.contains(part), "{part} missing in: {shown}");
        }
    }

    #[test]
    fn server_is_picked_by_number_name_or_url() {
        assert_eq!(server("3\n").0.unwrap(), "dev");
        assert_eq!(server("DEV\n").0.unwrap(), "dev");
        assert_eq!(server("https://api.example.org\n").0.unwrap(), "https://api.example.org");
    }

    #[test]
    fn server_has_no_default_and_is_asked_again_until_valid() {
        assert_eq!(server("\n0\n99\nnonsense\n2\n").0.unwrap(), "stage");
    }

    #[test]
    fn server_prompt_ends_when_input_ends() {
        assert!(matches!(server("nonsense\n").0, Err(Diagnostic::Usage(_))));
    }

    #[test]
    fn remembered_user_is_offered_and_taken_with_enter() {
        let (answer, shown) = user(Some("me@example.org"), "\n");
        assert_eq!(answer.unwrap(), "me@example.org");
        assert!(shown.contains("me@example.org"), "{shown}");
    }

    #[test]
    fn typed_user_replaces_the_remembered_one() {
        assert_eq!(user(Some("me@example.org"), "root\n").0.unwrap(), "root");
    }

    #[test]
    fn user_is_asked_again_when_empty_and_none_is_remembered() {
        assert_eq!(user(None, "\n  \nme\n").0.unwrap(), "me");
    }

    #[test]
    fn user_prompt_ends_when_input_ends() {
        assert!(matches!(user(None, "").0, Err(Diagnostic::Usage(_))));
    }
}
