//! Line questions of the terminal wizards.

use std::io::IsTerminal;

use impkeeper_security::secret_input::prompt_terminal_line;
use zeroize::Zeroizing;

type Failure = Box<dyn std::error::Error>;

/// The wizards ask on standard error and keep standard output for the result.
pub(crate) fn require_terminal() -> Result<(), Failure> {
    if std::io::stdin().is_terminal() && std::io::stderr().is_terminal() {
        Ok(())
    } else {
        Err("terminal_required: use flags or --manifest without a terminal".into())
    }
}

/// Lines pasted earlier must not answer a confirmation.
pub(crate) fn discard_input() {
    // SAFETY: only discards unread terminal input.
    unsafe { libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH) };
}

pub(crate) fn line(prompt: &str, hidden: bool) -> Result<Zeroizing<String>, Failure> {
    prompt_terminal_line(libc::STDIN_FILENO, prompt, hidden)
        .map_err(|_| "terminal unreadable")?
        .ok_or_else(|| "setup_aborted".into())
}

/// The trimmed answer, or the default for an empty one. Without a default the
/// question is repeated.
pub(crate) fn ask(question: &str, default: Option<&str>) -> Result<String, Failure> {
    let prompt = match default {
        Some(default) => format!("{question} [{default}]: "),
        None => format!("{question}: "),
    };
    loop {
        let answer = line(&prompt, false)?;
        let answer = answer.trim();
        if !answer.is_empty() {
            return Ok(answer.to_string());
        }
        if let Some(default) = default {
            return Ok(default.to_string());
        }
    }
}

pub(crate) fn choose(question: &str, choices: &[&str], default: &str) -> Result<String, Failure> {
    let question = format!("{question} ({})", choices.join("/"));
    loop {
        let answer = ask(&question, Some(default))?;
        if choices.contains(&answer.as_str()) {
            return Ok(answer);
        }
        eprintln!("Please answer one of: {}", choices.join(", "));
    }
}
