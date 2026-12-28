#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Run,
    Stop,
}

pub fn name(command: Command) -> &'static str {
    if command == Command::Run { "run" } else { "stop" }
}
