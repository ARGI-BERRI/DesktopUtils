#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod daemon;
mod ddcci;
mod popup;

use wincommon::cli::{attach_parent_console, cli_eprintln, cli_println};
use wincommon::dpi::enable_per_monitor_dpi;

use crate::config::load_config;
use crate::daemon::{apply_profile_config, run_daemon};
use crate::ddcci::{ValueChange, apply_monitor_changes, list_monitors, parse_value_change};

fn print_help() {
    cli_println(
        "DisplayController - Lightweight 0-VRAM DDC/CI brightness & contrast utility\n\
         \n\
         Usage:\n\
           DisplayController [daemon]                 Run resident tray daemon\n\
           DisplayController list                     List monitors and current brightness/contrast\n\
           DisplayController set [options]            Set brightness/contrast via DDC/CI\n\
             --monitor <idx|all>                  Target monitor index or 'all' (default: all)\n\
             --brightness <0-100|+N|-N>           Set or adjust brightness\n\
             --contrast <0-100|+N|-N>             Set or adjust contrast\n\
           DisplayController profile <name>           Apply a named profile from DisplayController.toml\n\
           DisplayController --help | -h              Show this help",
    );
}

fn cmd_list() -> i32 {
    let monitors = list_monitors();
    if monitors.is_empty() {
        cli_println("No monitors detected.");
        return 0;
    }
    for m in monitors {
        let bri = m
            .brightness
            .map_or_else(|| "unsupported".to_string(), |v| format!("{v}%"));
        let con = m
            .contrast
            .map_or_else(|| "unsupported".to_string(), |v| format!("{v}%"));
        cli_println(&format!(
            "[{}] {} ({}) | brightness: {}, contrast: {}",
            m.index, m.description, m.device_name, bri, con
        ));
    }
    0
}

fn cmd_set(args: &[String]) -> i32 {
    let mut target: Option<usize> = None;
    let mut brightness: Option<ValueChange> = None;
    let mut contrast: Option<ValueChange> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--monitor" | "-m" => {
                let Some(val) = args.get(i + 1) else {
                    cli_eprintln("missing value for --monitor");
                    return 2;
                };
                if val.eq_ignore_ascii_case("all") {
                    target = None;
                } else {
                    match val.parse::<usize>() {
                        Ok(idx) => target = Some(idx),
                        Err(_) => {
                            cli_eprintln(&format!("invalid monitor index '{val}'"));
                            return 2;
                        }
                    }
                }
                i += 2;
            }
            "--brightness" | "-b" => {
                let Some(val) = args.get(i + 1) else {
                    cli_eprintln("missing value for --brightness");
                    return 2;
                };
                match parse_value_change(val) {
                    Ok(chg) => brightness = Some(chg),
                    Err(e) => {
                        cli_eprintln(&e);
                        return 2;
                    }
                }
                i += 2;
            }
            "--contrast" | "-c" => {
                let Some(val) = args.get(i + 1) else {
                    cli_eprintln("missing value for --contrast");
                    return 2;
                };
                match parse_value_change(val) {
                    Ok(chg) => contrast = Some(chg),
                    Err(e) => {
                        cli_eprintln(&e);
                        return 2;
                    }
                }
                i += 2;
            }
            other => {
                cli_eprintln(&format!("unknown option '{other}'"));
                return 2;
            }
        }
    }

    if brightness.is_none() && contrast.is_none() {
        cli_eprintln("specify --brightness and/or --contrast");
        return 2;
    }

    let updated = apply_monitor_changes(target, brightness, contrast);
    cli_println(&format!("Updated {updated} monitor(s)."));
    if updated > 0 { 0 } else { 1 }
}

fn cmd_profile(args: &[String]) -> i32 {
    let Some(name) = args.first() else {
        cli_eprintln("usage: DisplayController profile <name>");
        return 2;
    };
    let (path, res) = load_config();
    let cfg = match res {
        Ok(c) => c,
        Err(e) => {
            cli_eprintln(&e);
            return 1;
        }
    };
    let Some(prof) = cfg.profiles.get(name) else {
        cli_eprintln(&format!(
            "profile '{name}' not found in {}",
            path.display()
        ));
        return 1;
    };
    let updated = apply_profile_config(prof);
    cli_println(&format!("Applied profile '{name}' to {updated} monitor(s)."));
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
        "list" => cmd_list(),
        "set" => cmd_set(&args[1..]),
        "profile" => cmd_profile(&args[1..]),
        other => {
            cli_eprintln(&format!("unknown command '{other}'"));
            print_help();
            2
        }
    };
    std::process::exit(code);
}
