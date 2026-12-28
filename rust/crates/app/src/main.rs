mod cli;
mod gui;
mod paths;
mod selftest;

use std::path::PathBuf;

fn main() {
    cli::enable_utf8_console();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // 无参数或带界面开关就开界面，其余交给命令行。
    let project = project_argument(&args);
    let mock = args.iter().any(|arg| arg == "--mock");
    let tab = tab_argument(&args);
    let code = if project.is_some() || mock || tab.is_some() || args.is_empty() {
        gui::run(project, mock, tab)
    } else {
        cli::run()
    };
    std::process::exit(code);
}

fn project_argument(args: &[String]) -> Option<PathBuf> {
    for (index, arg) in args.iter().enumerate() {
        if arg == "--project" || arg == "-p" {
            return args.get(index + 1).map(PathBuf::from);
        }
        if let Some(value) = arg.strip_prefix("--project=") {
            return Some(PathBuf::from(value));
        }
    }
    None
}

fn tab_argument(args: &[String]) -> Option<String> {
    for (index, arg) in args.iter().enumerate() {
        if arg == "--tab" {
            return args.get(index + 1).cloned();
        }
        if let Some(value) = arg.strip_prefix("--tab=") {
            return Some(value.to_string());
        }
    }
    None
}
