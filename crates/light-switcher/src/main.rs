#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod daemon;
mod solar;
mod theme;

use wincommon::cli::{attach_parent_console, cli_eprintln, cli_println};
use wincommon::dpi::enable_per_monitor_dpi;

use crate::config::{ScheduleMode, load_config};
use crate::daemon::{compute_schedule, run_daemon};
use crate::solar::current_local_clock;
use crate::theme::{Theme, apply_theme, read_theme_state, run_hook_command};

fn print_help() {
    cli_println(
        "LightSwitcher - Lightweight 0-VRAM Windows Light/Dark theme scheduler\n\
         \n\
         Usage:\n\
           LightSwitcher [daemon]    Run resident scheduler + tray icon\n\
           LightSwitcher light       Switch to Light theme and exit\n\
           LightSwitcher dark        Switch to Dark theme and exit\n\
           LightSwitcher toggle      Toggle current Light/Dark theme and exit\n\
           LightSwitcher status      Show current theme and today's schedule\n\
           LightSwitcher --help|-h   Show this help",
    );
}

fn cmd_set_theme(target: Option<Theme>) -> i32 {
    let (_, cfg_res) = load_config();
    let cfg = cfg_res.unwrap_or_default();
    let next = target.unwrap_or_else(|| read_theme_state().effective_theme().flipped());

    if let Err(e) = apply_theme(next, cfg.apply_to_apps, cfg.apply_to_system) {
        cli_eprintln(&e);
        return 1;
    }

    match next {
        Theme::Light => run_hook_command(&cfg.on_light_cmd),
        Theme::Dark => run_hook_command(&cfg.on_dark_cmd),
    }

    cli_println(&format!("Switched theme to {}.", next.as_str()));
    0
}

fn cmd_status() -> i32 {
    let (path, cfg_res) = load_config();
    let cfg = cfg_res.unwrap_or_default();
    let state = read_theme_state();
    let clock = current_local_clock();

    let apps_s = match state.apps_light {
        Some(true) => "light",
        Some(false) => "dark",
        None => "unset",
    };
    let sys_s = match state.system_light {
        Some(true) => "light",
        Some(false) => "dark",
        None => "unset",
    };

    cli_println(&format!(
        "Current theme: {} (apps={apps_s}, system={sys_s})",
        state.effective_theme().as_str()
    ));

    let mode_s = match cfg.mode {
        ScheduleMode::Fixed => "fixed",
        ScheduleMode::Solar => "solar",
    };
    if let Some((l, d, expected)) = compute_schedule(&cfg, &clock) {
        cli_println(&format!(
            "Schedule ({mode_s}): light={:02}:{:02}, dark={:02}:{:02} -> expected={}",
            l / 60,
            l % 60,
            d / 60,
            d % 60,
            expected.as_str()
        ));
    } else {
        cli_println(&format!(
            "Schedule ({mode_s}): unavailable today (polar region)"
        ));
    }
    cli_println(&format!("Config: {}", path.display()));
    0
}

fn main() {
    enable_per_monitor_dpi();
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.is_empty() || args[0] == "daemon" {
        let code = run_daemon();
        std::process::exit(code);
    }

    attach_parent_console();
    let code = match args[0].as_str() {
        "--help" | "-h" | "help" => {
            print_help();
            0
        }
        "light" => cmd_set_theme(Some(Theme::Light)),
        "dark" => cmd_set_theme(Some(Theme::Dark)),
        "toggle" => cmd_set_theme(None),
        "status" => cmd_status(),
        other => {
            cli_eprintln(&format!("unknown command '{other}'"));
            print_help();
            2
        }
    };
    std::process::exit(code);
}
