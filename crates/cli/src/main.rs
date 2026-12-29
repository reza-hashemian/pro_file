use clap::{Parser, Subcommand};
use pro_file_rules::{Config, Decision, Encrypt, Rules, Why};
use pro_file_sync::{
    Action, Destination, Issue, Options, Plan, Worker, execute, plan, restore, verify,
};
use std::collections::BTreeMap;
use std::error::Error;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Backs up folders by your own rules.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print a commented rules file to start from
    Sample,
    /// Set up the destination folder, once
    Init { rules: PathBuf },
    /// Show what a sync would do, without changing any file
    Plan {
        rules: PathBuf,
        /// Compare the content of every file
        #[arg(long)]
        full: bool,
        /// List every file
        #[arg(long, conflicts_with = "json")]
        list: bool,
        #[arg(long)]
        json: bool,
    },
    /// Bring the destination up to date
    Sync {
        rules: PathBuf,
        #[arg(long)]
        full: bool,
        /// Do not ask before starting
        #[arg(long, short)]
        yes: bool,
        /// Go on even if most files disappeared from the source
        #[arg(long)]
        allow_mass_removal: bool,
    },
    /// Set a password and store sensitive files encrypted from now on
    Encrypt {
        rules: PathBuf,
        /// Which files; without it `.env*`, keys and certificates
        patterns: Vec<String>,
    },
    /// Tell which rule decides about a file
    Explain { rules: PathBuf, file: PathBuf },
    /// Read the whole backup and check it against its hashes
    Verify { backup: PathBuf },
    /// Rebuild the original folder from a backup
    Restore { backup: PathBuf, to: PathBuf },
}

/// 0: complete. 1: stopped. 2: finished, but some files need attention.
fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(2),
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn load(path: &Path) -> Result<Arc<Rules>, Box<dyn Error>> {
    Ok(Arc::new(Rules::new(Config::load(path)?)?))
}

fn worker_for(rules: &Rules) -> Worker {
    Worker::new(Duration::from_secs(rules.config().safety.stall_seconds))
}

fn run(command: Command) -> Result<bool, Box<dyn Error>> {
    match command {
        Command::Sample => print!("{}", pro_file_rules::sample()),
        Command::Init { rules } => {
            let root = Destination::init(load(&rules)?.config())?;
            println!("Ready: {}", root.display());
        }
        Command::Plan {
            rules,
            full,
            list,
            json,
        } => {
            let rules = load(&rules)?;
            let options = Options {
                full,
                ..Options::default()
            };
            let mut dest = Destination::open(rules.config())?;
            let plan = make_plan(&rules, &mut dest, &mut worker_for(&rules), &options)?;
            if json {
                serde_json::to_writer(std::io::stdout().lock(), &plan)?;
                println!();
            } else {
                show_plan(&plan, list);
            }
            return Ok(plan.blocked.is_none());
        }
        Command::Sync {
            rules,
            full,
            yes,
            allow_mass_removal,
        } => {
            let rules = load(&rules)?;
            let options = Options {
                full,
                allow_mass_removal,
            };
            let mut dest = Destination::open(rules.config())?;
            let mut worker = worker_for(&rules);
            let plan = make_plan(&rules, &mut dest, &mut worker, &options)?;
            show_plan(&plan, false);
            if let Some(blocked) = &plan.blocked {
                return Err(blocked.to_string().into());
            }
            if !yes && !plan.is_up_to_date() && !confirm()? {
                println!("Nothing was changed.");
                return Ok(true);
            }
            let mut line = Progress::new();
            let report = execute(&plan, &rules, &mut dest, &mut worker, &mut |e| {
                line.show(|| {
                    format!(
                        "{}/{}  {} of {}  {}",
                        e.done,
                        e.total,
                        size(e.bytes_done),
                        size(e.bytes_total),
                        e.path.display()
                    )
                })
            })?;
            line.clear();
            println!(
                "Done. Copied {} files ({}), {} of them newer versions. {} already up to date, {} links, {} moved along, {} moved to the archive.",
                report.copied,
                size(report.copied_bytes),
                report.replaced,
                report.same,
                report.links,
                report.moved,
                report.archived
            );
            // Notes were part of the plan already.
            show_issues(report.issues.iter().filter(|i| !i.kind.is_note()));
            return Ok(report.is_complete());
        }
        Command::Encrypt { rules, patterns } => {
            let text = std::fs::read_to_string(&rules)?;
            let config = Config::parse(&text)?;
            let dest = Destination::open(&config)?;
            println!("Without this password nobody can open these files, and nobody can reset it.");
            let password = rpassword::prompt_password("Password: ")?;
            if password != rpassword::prompt_password("Again: ")? {
                return Err("the two passwords are not the same".into());
            }
            let key = dest.set_password(&password)?;
            let patterns = match (patterns.is_empty(), config.encrypt.patterns.is_empty()) {
                (false, _) => patterns,
                (true, false) => config.encrypt.patterns,
                (true, true) => Encrypt::USUAL.map(String::from).to_vec(),
            };
            let part = rules.with_extension("part");
            std::fs::write(&part, pro_file_rules::encrypt(&text, &patterns, &key)?)?;
            std::fs::rename(&part, &rules)?;
            println!("The next sync encrypts: {}", patterns.join(" "));
        }
        Command::Explain { rules, file } => {
            let rules = load(&rules)?;
            let rel = file.strip_prefix(&rules.config().source).unwrap_or(&file);
            if rel.is_absolute() {
                return Err(format!(
                    "{} is not inside {}",
                    file.display(),
                    rules.config().source.display()
                )
                .into());
            }
            println!("{}", describe(&rules.explain(rel)));
        }
        Command::Verify { backup } => {
            let dest = Destination::open_existing(&backup)?;
            let mut line = Progress::new();
            let mut worker = Worker::new(Duration::from_secs(20));
            let report = verify(&dest, &mut worker, &mut |i, n| {
                line.show(|| format!("{i}/{n}"))
            })?;
            line.clear();
            println!(
                "{} files are intact, {} have no recorded hash.",
                report.good, report.without_hash
            );
            show_issues(report.issues.iter());
            return Ok(report.issues.is_empty());
        }
        Command::Restore { backup, to } => {
            let dest = Destination::open_existing(&backup)?;
            let mut line = Progress::new();
            let mut worker = Worker::new(Duration::from_secs(20));
            let key = match dest.is_locked() {
                true => Some(dest.unlock(&rpassword::prompt_password("Password: ")?)?),
                false => None,
            };
            let report = restore(&dest, &to, key, &mut worker, &mut |i, n| {
                line.show(|| format!("{i}/{n}"))
            })?;
            line.clear();
            println!(
                "Restored {} files and {} links.",
                report.files, report.links
            );
            if !report.setup.is_empty() {
                println!("To install what is not in the backup:");
            }
            for step in &report.setup {
                println!("  {}$ {}", step.folder, step.command);
            }
            show_issues(report.issues.iter());
            return Ok(report.issues.is_empty());
        }
    }
    Ok(true)
}

fn make_plan(
    rules: &Arc<Rules>,
    dest: &mut Destination,
    worker: &mut Worker,
    options: &Options,
) -> Result<Plan, pro_file_sync::Error> {
    let mut line = Progress::new();
    let plan = plan(rules, dest, worker, options, &mut |i, n| {
        line.show(|| format!("comparing {i}/{n}"))
    });
    line.clear();
    plan
}

fn confirm() -> Result<bool, Box<dyn Error>> {
    if !std::io::stdin().is_terminal() {
        return Err("add --yes to run without a question".into());
    }
    print!("Start? [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes"))
}

fn show_plan(plan: &Plan, list: bool) {
    if list {
        for step in &plan.steps {
            let what = match &step.action {
                Action::Same { .. } => "same".into(),
                Action::MakeDir => "folder".into(),
                Action::Copy { reason } => format!("copy ({reason:?})").to_lowercase(),
                Action::Move { from } => format!("move from {from}"),
                Action::Link => "link".into(),
                Action::RecordLink => "record link".into(),
            };
            println!("{what:<20} {}", step.entry.rel.display());
        }
        for gone in &plan.gone {
            println!("{:<20} {}", "gone", gone.dest);
        }
    }
    println!(
        "{} files to copy ({}), {} up to date, {} gone from the source.",
        plan.copy_files,
        size(plan.copy_bytes),
        plan.same_files,
        plan.gone.iter().filter(|g| !g.is_dir).count()
    );
    if plan.moved_files > 0 {
        println!(
            "{} files only moved in the source. They are moved here too, not copied again.",
            plan.moved_files
        );
    }
    if !plan.environments.is_empty() {
        println!(
            "The libraries of {} Python projects without a list are written down too.",
            plan.environments.len()
        );
    }
    if plan.kept_despite_rules > 0 {
        println!(
            "{} files are now left out by your rules. Their old copies stay in the backup.",
            plan.kept_despite_rules
        );
    }
    let mut groups: BTreeMap<String, (usize, &Path)> = BTreeMap::new();
    for item in &plan.excluded {
        groups.entry(reason(&item.why)).or_insert((0, &item.rel)).0 += 1;
    }
    if !groups.is_empty() {
        println!("Left out:");
    }
    for (why, (count, example)) in groups {
        println!("  {count:>5}  {why}, such as {}", example.display());
    }
    show_issues(plan.issues.iter());
}

fn show_issues<'a>(issues: impl Iterator<Item = &'a Issue>) {
    const SHOWN: usize = 40;
    let all: Vec<_> = issues.collect();
    if !all.is_empty() {
        println!("Needs attention ({}):", all.len());
    }
    for issue in all.iter().take(SHOWN) {
        println!("  {}: {}", issue.path.display(), issue.message);
    }
    if all.len() > SHOWN {
        println!("  and {} more; `plan --json` lists all", all.len() - SHOWN);
    }
}

fn reason(why: &Why) -> String {
    match why {
        Why::Rebuildable { kind } => format!("can be rebuilt ({kind:?})"),
        Why::AlwaysKeep { pattern } => format!("always_keep \"{pattern}\""),
        Why::IgnoreFile { file, pattern } => format!(
            "\"{pattern}\" in {}",
            file.file_name().unwrap_or_default().display()
        ),
        Why::CompareGroup { number, pattern } => {
            format!("compare group {number}, \"{pattern}\"")
        }
        Why::NotNeeded { pattern } => format!("not_needed \"{pattern}\""),
        Why::VmImage => "virtual machine image".into(),
        Why::Default => "no special rule".into(),
        Why::StateFolder => "belongs to the backup itself".into(),
        Why::SystemFolder => "belongs to the system, not to you".into(),
    }
}

fn describe(decision: &Decision) -> String {
    match decision {
        Decision::Include { method, why } => {
            format!("copied, compared by {method:?}: {}", reason(why))
        }
        Decision::Exclude { why } => format!("left out: {}", reason(why)),
        Decision::Ask { why } => format!("waits for your decision: {}", reason(why)),
    }
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{:.0} kB", bytes as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}

/// One line on the terminal that rewrites itself. Silent when piped.
struct Progress {
    enabled: bool,
    last: Option<Instant>,
}

impl Progress {
    fn new() -> Self {
        Self {
            enabled: std::io::stderr().is_terminal(),
            last: None,
        }
    }

    fn show(&mut self, text: impl FnOnce() -> String) {
        let recent = |t: Instant| t.elapsed() < Duration::from_millis(100);
        if !self.enabled || self.last.is_some_and(recent) {
            return;
        }
        self.last = Some(Instant::now());
        let line: String = text().chars().take(100).collect();
        eprint!("\r\x1b[K{line}");
    }

    fn clear(&mut self) {
        if self.last.take().is_some() {
            eprint!("\r\x1b[K");
        }
    }
}
