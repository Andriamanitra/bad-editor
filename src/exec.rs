use std::error::Error;
use std::fmt::Display;
use std::path::Path;
use std::process::Command;
use std::os::unix::process::CommandExt;

use crossterm::cursor::{Hide as HideCursor, Show as ShowCursor};
use crossterm::event::{
    DisableMouseCapture,
    EnableMouseCapture,
};
use crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::event::EnableBracketedPaste;

#[derive(Debug)]
pub enum ExecError {
    InvalidTemplate,
    NonUTF8Path,
    NotFound { executable: String },
    PermissionDenied { executable: String },
    Unknown(std::io::Error),
}

impl Display for ExecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExecError::InvalidTemplate => f.write_str("exec error: invalid template"),
            ExecError::NonUTF8Path => f.write_str("exec error: file path must be valid UTF-8"),
            ExecError::NotFound { executable } => write!(f, "exec error: cannot execute {executable} (no such file)"),
            ExecError::PermissionDenied { executable } => write!(f, "exec error: cannot execute {executable} (permission denied)"),
            ExecError::Unknown(error) => write!(f, "exec error: {error}"),
        }
    }
}

impl Error for ExecError {}

fn execute_interactive_command(command: Command) -> Result<(), ExecError> {
    fn run_the_command(mut command: Command) -> std::io::Result<()> {
        print_header(&command);

        let status = unsafe {
            // We need to ignore SIGTTOU to be able to call tcsetpgrp from a
            // member of a background process group or we'll get a nasty crash
            // with no error message!
            libc::signal(libc::SIGTTOU, libc::SIG_IGN);

            // It is important for the child to be in a new process group so it
            // can become the foreground process group on its own. 0 is a sentinel
            // value for creating a new process group.
            // FIXME: If the editor is killed by a signal while a command is running,
            // the child process should also be killed.
            let mut child = command.process_group(0).spawn()?;

            let old_foreground_process_group = libc::tcgetpgrp(0);

            // Make child the foreground process group for the terminal
            libc::tcsetpgrp(0, child.id() as i32);

            // We can ignore the return value because subsequent calls to
            // child.wait() will return the same thing.
            let _ = child.wait();

            // Make the editor's process group the foreground process group again.
            libc::tcsetpgrp(0, old_foreground_process_group);

            // It's good practice to restore the signal handler; not sure if it
            // ever actually matters though.
            libc::signal(libc::SIGTTOU, libc::SIG_DFL);

            child.wait()
        };

        print_status(status?);

        let mut buf = String::new();
        std::io::stdin().read_line(&mut buf)?;
        Ok(())
    }

    crossterm::execute!(std::io::stdout(), LeaveAlternateScreen, ShowCursor, DisableMouseCapture)
        .and_then(|_| crossterm::terminal::disable_raw_mode())
        .expect("this already succeeded when starting the editor so it should not fail now");

    let executable = crate::quote_path(&command.get_program().to_string_lossy());
    let result = run_the_command(command).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => ExecError::NotFound { executable },
        std::io::ErrorKind::PermissionDenied => ExecError::PermissionDenied { executable },
        _ => ExecError::Unknown(err)
    });

    crossterm::execute!(std::io::stdout(), EnterAlternateScreen, HideCursor, EnableMouseCapture, EnableBracketedPaste)
        .and_then(|_| crossterm::terminal::enable_raw_mode())
        .expect("this already succeeded when starting the editor so it should not fail now");

    result
}

fn parse_command(s: &str) -> Result<Command, ExecError> {
    let parts = shlex::split(s).ok_or(ExecError::InvalidTemplate)?;
    let (cmd, args) = parts.split_first().ok_or(ExecError::InvalidTemplate)?;
    let mut cmd = Command::new(cmd);
    cmd.args(args);
    Ok(cmd)
}

pub fn execute_interactive_command_from_string(template: &str) -> Result<(), ExecError> {
    let command = parse_command(template)?;
    execute_interactive_command(command)
}

pub fn execute_interactive_command_from_template(template: &str, path: &Path) -> Result<(), ExecError> {
    let filled_template = if template.contains("%f") {
        let stringified_path = path.to_str().ok_or(ExecError::NonUTF8Path)?;
        &template.replace("%f", stringified_path)
    } else {
        template
    };
    let command = parse_command(filled_template)?;
    execute_interactive_command(command)
}


macro_rules! println_styled {
    ($content:expr $(, fg: $fg:expr)? $(, bg: $bg:expr)? $(,)?) => {{
        use crossterm::style::{SetForegroundColor, SetBackgroundColor, ResetColor, Print};
        use crossterm::terminal::{Clear, ClearType};

        macro_rules! __styled_or_default {
            (, $default:expr) => { $default };
            ($value:expr, $default:expr) => { $value };
        }

        let fg = __styled_or_default!($($fg)?, crossterm::style::Color::White);
        let bg = __styled_or_default!($($bg)?, crossterm::style::Color::from((0x12, 0x27, 0x38)));

        let _ = crossterm::execute!(
            std::io::stdout(),
            SetForegroundColor(fg),
            SetBackgroundColor(bg),
            Clear(ClearType::CurrentLine),
            Print(format!($content)),
            ResetColor,
            Print("\n"),
        );
    }};
}

fn print_header(command: &Command) {
    let program = crate::quote_path(&command.get_program().to_string_lossy());
    let args = command.get_args().fold(String::new(), |mut acc, s| {
        acc.push(' ');
        acc.push_str(&crate::quote_path(&s.to_string_lossy()));
        acc
    });

    println_styled!(" EXEC", fg: crossterm::style::Color::from((0x1e, 0x40, 0x5b)));
    println_styled!("   {program}{args}");
    println_styled!("");
}

fn print_status(status: std::process::ExitStatus) {
    println_styled!("");
    match status.code() {
        Some(code) => println_styled!("   Exited with status code {code} (press Enter to return to editor)"),
        None => println_styled!("   Process terminated by signal (press Enter to return to editor)")
    };
    println_styled!("");
}
