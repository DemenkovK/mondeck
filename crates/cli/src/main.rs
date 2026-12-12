//! `mondeckctl`: monitor control from the command line.
//!
//! Besides everyday use in scripts, this is the tool for finding out how a
//! monitor behaves: `caps`, `dump` and `watch` show what it reports, and
//! `set` writes any VCP code.

mod output;

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use mondeck_core::action::{self, Action, Target};
use mondeck_core::config::Config;
use mondeck_core::ddc::{Ddc, RetryPolicy, retry};
use mondeck_core::engine::Engine;
use mondeck_core::vcp::{self, VcpValue};
use mondeck_win::ddc::WinBackend;
use mondeck_win::{process, settings};

/// Codes whose value changes on its own (frequencies, usage time, change
/// flags). They only add noise when looking for the effect of a setting.
const VOLATILE_CODES: [u8; 5] = [0x02, 0x52, 0xAC, 0xAE, 0xC0];

const PROBE_RETRIES: u32 = 2;
const PROBE_RETRY_PAUSE: Duration = Duration::from_millis(700);

#[derive(Parser)]
#[command(name = "mondeckctl", version, about = "Control monitors over DDC/CI")]
struct Cli {
    /// Monitor number from `list`. Defaults to all monitors for `do`, and to
    /// the only monitor for everything else.
    #[arg(short, long, global = true)]
    monitor: Option<usize>,

    /// Configuration file to use instead of the default one.
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    /// Report what goes wrong while talking to the monitors.
    #[arg(short, long, global = true)]
    verbose: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List monitors with their current state and input ids.
    List,
    /// Show what a monitor says it supports.
    Caps,
    /// Read a VCP code: a number such as 0x10, or brightness, contrast,
    /// volume, mute, input, power.
    Get { code: String },
    /// Write a VCP code directly. Code as for `get`; value as a number.
    Set {
        code: String,
        value: String,
        /// Send from this DDC source address instead of the standard 0x51,
        /// through the graphics driver. LG's input select wants 0x50.
        #[arg(long)]
        source: Option<String>,
    },
    /// Run an action: brightness:+10, volume:30, mute, input:hdmi1,
    /// control:usb:pc.
    Do { action: String },
    /// Read every VCP code the monitor lists.
    Dump {
        /// Try all 256 codes instead of the listed ones.
        #[arg(long)]
        all: bool,
    },
    /// Print VCP values as they change. To find a vendor code, start this and
    /// change the setting in the monitor's own menu.
    Watch {
        /// Pause between sweeps, in milliseconds.
        #[arg(long, default_value_t = 500)]
        interval: u64,
        /// Watch all 256 codes instead of the listed ones.
        #[arg(long)]
        all: bool,
    },
    /// Show where the configuration file is, or check it.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
}

#[derive(Subcommand)]
enum ConfigCommand {
    /// Print the path of the configuration file.
    Path,
    /// Validate the configuration file.
    Check,
}

fn main() -> std::process::ExitCode {
    process::load_libraries_from_system_only();
    if process::is_elevated() {
        process::restore_system_locations();
    }
    match run(Cli::parse()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Prints log records to the standard error stream.
struct StderrLogger;

impl log::Log for StderrLogger {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        eprintln!(
            "{}: {}",
            record.level().as_str().to_lowercase(),
            record.args()
        );
    }

    fn flush(&self) {}
}

fn run(cli: Cli) -> Result<()> {
    if cli.verbose && log::set_logger(&StderrLogger).is_ok() {
        log::set_max_level(log::LevelFilter::Debug);
    }
    let config_path = cli.config.clone().unwrap_or_else(settings::config_path);

    if let Command::Config { command } = &cli.command {
        return match command {
            ConfigCommand::Path => {
                println!("{}", config_path.display());
                Ok(())
            }
            ConfigCommand::Check => {
                let config = settings::load_config(&config_path)?;
                println!("{}", output::config_summary(&config));
                Ok(())
            }
        };
    }

    // A broken configuration should not get in the way of looking at the
    // hardware, so it only costs the profiles.
    let config = settings::load_config(&config_path).unwrap_or_else(|error| {
        eprintln!("warning: {error}; continuing without profiles");
        Config::default()
    });
    let mut engine = Engine::new(WinBackend, config);
    engine.rescan();
    // A capabilities request that collided with other DDC traffic leaves a
    // monitor half-known. This is a one-shot program, so wait and ask again
    // rather than answer from a guess.
    for _ in 0..PROBE_RETRIES {
        if !engine.sessions().iter().any(|session| !session.complete) {
            break;
        }
        std::thread::sleep(PROBE_RETRY_PAUSE);
        engine.retry_incomplete();
        engine.rescan();
    }

    match cli.command {
        Command::List => list(&mut engine),
        Command::Caps => caps(&engine, cli.monitor),
        Command::Get { code } => get(&mut engine, cli.monitor, &code),
        Command::Set {
            code,
            value,
            source,
        } => set(&mut engine, cli.monitor, &code, &value, source.as_deref()),
        Command::Do { action } => perform(&mut engine, cli.monitor, &action),
        Command::Dump { all } => dump(&mut engine, cli.monitor, all),
        Command::Watch { interval, all } => watch(
            &mut engine,
            cli.monitor,
            Duration::from_millis(interval),
            all,
        ),
        Command::Config { .. } => unreachable!("handled above"),
    }
}

type WinEngine = Engine<WinBackend>;

/// Index of the monitor a command applies to: the requested one, or the only
/// one there is.
fn pick(engine: &WinEngine, requested: Option<usize>) -> Result<usize> {
    output::pick_monitor(engine.sessions().len(), requested).map_err(|message| anyhow!(message))
}

fn code_of(text: &str) -> Result<u8> {
    vcp::named_code(text)
        .or_else(|| vcp::parse_code(text))
        .ok_or_else(|| anyhow!("{text:?} is neither a VCP code nor a feature name"))
}

fn list(engine: &mut WinEngine) -> Result<()> {
    let states = engine.refresh();
    for (index, state) in states.iter().enumerate() {
        let session = engine.session_mut(index).context("monitor disappeared")?;
        print!(
            "{}",
            output::monitor_summary(index + 1, &session.info, state)
        );
        if !session.complete {
            println!("   the monitor did not send its capabilities: inputs are unknown");
        }
        // Only of interest when some command has to bypass the Windows DDC
        // interface.
        let needs_bus = state
            .layout
            .inputs
            .iter()
            .any(|input| input.source.is_some())
            || state
                .layout
                .controls
                .iter()
                .any(|control| control.options.iter().any(|option| option.source.is_some()));
        if needs_bus {
            match session.device.raw_bus() {
                Ok(bus) if !bus.starts_with("Intel") || process::is_elevated() => {
                    println!("   direct I2C: {bus}");
                }
                Ok(bus) => println!(
                    "   direct I2C: {bus}; writing needs administrator rights, which this process lacks"
                ),
                Err(error) => println!("   direct I2C: unavailable: {error}"),
            }
        }
    }
    for info in engine.unsupported() {
        println!("{}", output::unsupported_summary(info));
    }
    if states.is_empty() && engine.unsupported().is_empty() {
        println!("no monitors found");
    }
    Ok(())
}

fn caps(engine: &WinEngine, monitor: Option<usize>) -> Result<()> {
    let session = &engine.sessions()[pick(engine, monitor)?];
    print!("{}", output::capabilities_summary(&session.capabilities));
    Ok(())
}

fn get(engine: &mut WinEngine, monitor: Option<usize>, code: &str) -> Result<()> {
    let code = code_of(code)?;
    let index = pick(engine, monitor)?;
    let session = engine.session_mut(index).context("monitor disappeared")?;
    let reply = retry(RetryPolicy::default(), || session.device.get_vcp(code))?;
    println!("{}", output::value_line(code, reply));
    Ok(())
}

fn set(
    engine: &mut WinEngine,
    monitor: Option<usize>,
    code: &str,
    value: &str,
    source: Option<&str>,
) -> Result<()> {
    let code = code_of(code)?;
    let value = vcp::parse_value(value).ok_or_else(|| anyhow!("{value:?} is not a VCP value"))?;
    let source = source
        .map(|text| vcp::parse_code(text).ok_or_else(|| anyhow!("{text:?} is not an address")))
        .transpose()?;
    let index = pick(engine, monitor)?;
    let session = engine.session_mut(index).context("monitor disappeared")?;
    retry(RetryPolicy::default(), || match source {
        Some(source) => session.device.set_vcp_from(source, code, value),
        None => session.device.set_vcp(code, value),
    })?;
    match source {
        Some(source) => println!("0x{code:02X} = {value} (0x{value:04X}) from 0x{source:02X}"),
        None => println!("0x{code:02X} = {value} (0x{value:04X})"),
    }
    Ok(())
}

fn perform(engine: &mut WinEngine, monitor: Option<usize>, action: &str) -> Result<()> {
    let action: Action = action.parse()?;
    if action == Action::ToggleFlyout {
        bail!("the flyout belongs to the tray application");
    }
    let target = match monitor {
        Some(number) => Target::Index(pick(engine, Some(number))?),
        None => Target::All,
    };
    let mut states = engine.refresh();
    let writes = action::apply(&mut states, target, &action);
    if writes.is_empty() {
        println!("nothing to do: already there, or no monitor has this control");
        return Ok(());
    }
    for write in &writes {
        if engine.write(write)? {
            println!(
                "0x{:02X} = {} (0x{:04X})",
                write.code, write.value, write.value
            );
        } else {
            println!("0x{:02X}: the monitor is already there", write.code);
        }
    }
    Ok(())
}

/// Codes to read for `dump` and `watch`.
fn codes_of(engine: &WinEngine, index: usize, all: bool) -> Vec<u8> {
    if all {
        (0..=u8::MAX).collect()
    } else {
        engine.sessions()[index]
            .capabilities
            .vcp
            .keys()
            .copied()
            .collect()
    }
}

fn read(device: &mut impl Ddc, code: u8) -> Option<VcpValue> {
    retry(RetryPolicy::new(2, Duration::from_millis(40)), || {
        device.get_vcp(code)
    })
    .ok()
}

fn dump(engine: &mut WinEngine, monitor: Option<usize>, all: bool) -> Result<()> {
    let index = pick(engine, monitor)?;
    let codes = codes_of(engine, index, all);
    let session = engine.session_mut(index).context("monitor disappeared")?;
    for code in codes {
        match read(&mut session.device, code) {
            Some(reply) => println!("{}", output::value_line(code, reply)),
            // With --all most codes do not exist; listing them is noise.
            None if all => {}
            None => println!("0x{code:02X}  no answer"),
        }
    }
    Ok(())
}

fn watch(
    engine: &mut WinEngine,
    monitor: Option<usize>,
    interval: Duration,
    all: bool,
) -> Result<()> {
    let index = pick(engine, monitor)?;
    let codes: Vec<u8> = codes_of(engine, index, all)
        .into_iter()
        .filter(|code| !VOLATILE_CODES.contains(code))
        .collect();
    let session = engine.session_mut(index).context("monitor disappeared")?;

    let started = Instant::now();
    let mut stdout = std::io::stdout();
    let mut last: Vec<Option<VcpValue>> = codes
        .iter()
        .map(|&code| read(&mut session.device, code))
        .collect();
    println!("watching {} codes; press Ctrl+C to stop", codes.len());
    stdout.flush()?;

    loop {
        std::thread::sleep(interval);
        for (slot, &code) in last.iter_mut().zip(&codes) {
            let now = read(&mut session.device, code);
            if now != *slot {
                println!(
                    "{}",
                    output::change_line(started.elapsed(), code, *slot, now)
                );
                // The output is usually redirected or piped while the user is
                // at the monitor's menu, so every line must go out at once.
                stdout.flush()?;
                *slot = now;
            }
        }
    }
}
