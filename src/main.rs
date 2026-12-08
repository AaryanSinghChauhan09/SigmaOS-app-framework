#![forbid(unsafe_code)]
//! SigmaOS-app-framework — declarative UI tree tool.
//!
//! Commands:
//!   check <file.ui>    Parse and validate a widget tree
//!   render <file.ui>   Print the rendered widget tree
//!   a11y <file.ui>     Dump the accessibility node tree
//!   stats <file.ui>    Widget counts by role
//!
//! Use `-` as <file> to read from stdin.

use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

use sigmaos_app_framework::ui;

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("app-framework: {msg}");
    ExitCode::FAILURE
}

fn usage() -> ! {
    eprintln!(
        "usage: sigmaos-app-framework <command> [file]\n\
         commands:\n\
         \x20 check <file.ui>\n\
         \x20 render <file.ui>\n\
         \x20 a11y <file.ui>\n\
         \x20 stats <file.ui>"
    );
    std::process::exit(2);
}

fn read_ui(path: &str) -> Result<String, ExitCode> {
    if path == "-" {
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| fail(format!("stdin: {e}")))?;
        Ok(s)
    } else {
        std::fs::read_to_string(Path::new(path)).map_err(|e| fail(format!("{path}: {e}")))
    }
}

fn load(path: &str) -> Result<ui::UiTree, ExitCode> {
    let text = read_ui(path)?;
    ui::parse(&text).map_err(|e| fail(format!("{path}: {e}")))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        usage();
    }
    let tree = match load(&args[1]) {
        Ok(t) => t,
        Err(c) => return c,
    };
    match args[0].as_str() {
        "check" => {
            println!("{}: {} widget(s) OK", args[1], tree.widget_count);
            ExitCode::SUCCESS
        }
        "render" => {
            println!("{}", tree.root.render());
            ExitCode::SUCCESS
        }
        "a11y" => {
            let mut nodes = Vec::new();
            ui::a11y_tree(&*tree.root, &mut nodes);
            for n in &nodes {
                let focus = if n.focusable { "focusable" } else { "" };
                println!("{:<12} {:<24} {}", n.role, n.label, focus);
            }
            ExitCode::SUCCESS
        }
        "stats" => {
            let mut nodes = Vec::new();
            ui::a11y_tree(&*tree.root, &mut nodes);
            let mut counts: std::collections::BTreeMap<&str, usize> =
                std::collections::BTreeMap::new();
            for n in &nodes {
                *counts.entry(n.role.as_str()).or_default() += 1;
            }
            println!("{}: {} widget(s)", args[1], tree.widget_count);
            for (role, n) in &counts {
                println!("  {role}: {n}");
            }
            ExitCode::SUCCESS
        }
        _ => usage(),
    }
}
