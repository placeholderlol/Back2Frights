use std::{
    error::Error,
    io::{self, BufWriter, Read, Seek, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use back2frights_packfile::{Entry, Packfile};
use clap::{Args, Parser, Subcommand};

#[derive(Parser)]
#[command(about = "Read entries from a PC Packfile.dat archive")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List all directory entries in their original order.
    List {
        archive: PathBuf,
        /// Print a JSON array of directory entries.
        #[arg(long)]
        json: bool,
    },
    /// Show metadata for a single entry.
    Inspect {
        archive: PathBuf,
        #[command(flatten)]
        entry: Selector,
    },
    /// Decode one entry to a new file.
    Extract {
        archive: PathBuf,
        #[command(flatten)]
        entry: Selector,
        /// Write to this path, which must not already exist.
        #[arg(long)]
        output: PathBuf,
    },
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct Selector {
    /// Select by zero-based directory index.
    #[arg(long)]
    index: Option<usize>,
    /// Select by stored name hash in decimal or 0x-prefixed hexadecimal.
    #[arg(long, value_parser = parse_hash)]
    hash: Option<u32>,
}

impl Selector {
    fn resolve<R: Read + Seek>(
        &self,
        archive: &Packfile<R>,
    ) -> Result<Entry, back2frights_packfile::Error> {
        if let Some(index) = self.index {
            archive.entry(index).copied()
        } else {
            archive
                .entry_by_hash(self.hash.expect("the CLI requires one selector"))
                .copied()
        }
    }
}

fn parse_hash(text: &str) -> Result<u32, std::num::ParseIntError> {
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16)
    } else {
        text.parse()
    }
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("packfile: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<(), Box<dyn Error>> {
    let path = match &command {
        Command::List { archive, .. }
        | Command::Inspect { archive, .. }
        | Command::Extract { archive, .. } => archive,
    };
    let mut archive =
        Packfile::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    match command {
        Command::List { json, .. } => {
            let mut stdout = BufWriter::new(io::stdout().lock());
            if json {
                serde_json::to_writer(&mut stdout, archive.entries())?;
                writeln!(stdout)?;
            } else {
                writeln!(
                    stdout,
                    "{:>6}  {:>10}  {:>10}  {:>10}  {:>10}",
                    "INDEX", "NAME HASH", "OFFSET", "STORED", "UNPACKED"
                )?;
                for entry in archive.entries() {
                    writeln!(
                        stdout,
                        "{:>6}  {:#010x}  {:>10}  {:>10}  {:>10}",
                        entry.index,
                        entry.name_hash,
                        entry.offset,
                        entry.stored_size,
                        entry.unpacked_size,
                    )?;
                }
            }
            stdout.flush()?;
        }
        Command::Inspect { entry, .. } => {
            let entry = entry.resolve(&archive)?;
            let mut stdout = io::stdout().lock();
            writeln!(stdout, "Index          {}", entry.index)?;
            writeln!(stdout, "Name hash      {:#010x}", entry.name_hash)?;
            writeln!(stdout, "Offset         {}", entry.offset)?;
            writeln!(stdout, "Stored size    {}", entry.stored_size)?;
            writeln!(stdout, "Unpacked size  {}", entry.unpacked_size)?;
            stdout.flush()?;
        }
        Command::Extract { entry, output, .. } => {
            let entry = entry.resolve(&archive)?;
            extract(&mut archive, entry.index, &output)?;
        }
    }
    Ok(())
}

fn extract<R: Read + Seek>(
    archive: &mut Packfile<R>,
    index: usize,
    output: &Path,
) -> Result<(), Box<dyn Error>> {
    let parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temp = tempfile::Builder::new()
        .prefix(".packfile-")
        .tempfile_in(parent)
        .map_err(|error| {
            format!(
                "could not create temporary file in {}: {error}",
                parent.display()
            )
        })?;
    archive.copy_entry(index, temp.as_file_mut())?;
    temp.as_file()
        .sync_all()
        .map_err(|error| format!("could not flush output for {}: {error}", output.display()))?;
    temp.persist_noclobber(output)
        .map_err(|error| format!("could not create {}: {}", output.display(), error.error))?;
    Ok(())
}
