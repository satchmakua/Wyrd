//! A Reeve workspace: the operator's settings, each plan's files, and the approvals.
//!
//! ```text
//! <dir>/reeve.json                 the operator's settings (reeve.config.v0)
//! <dir>/approvals.json             routines approved, each with its warrant
//! <dir>/plans/<name>/request.txt   what was asked
//! <dir>/plans/<name>/plan.wy       the plan
//! <dir>/plans/<name>/plan.limits.json, plan.planning.json
//! <dir>/plans/<name>/routine.wy    the library, the plan, and the entry point
//! <dir>/plans/<name>/warrant.json
//! <dir>/plans/<name>/planner-001.wyj, preview-001.wyj, execution-001.wyj, …
//! ```
//!
//! Every run's journal is kept: a plan's journals are its account, and none is written
//! over.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

/// A model the operator names: for the planner, or for a plan that asks a model about
/// text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelConfig {
    /// `provider/id`, exactly.
    pub id: String,
    /// Where its calls go, where that is not the provider's own endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// The environment variable that holds its key.
    pub credential: String,
    /// What it costs, `<in>:<out>` in dollars per million tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<String>,
    /// The most calls a run may make.
    pub calls: u64,
    /// The most tokens a run may use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    /// The most dollars a run may spend; needs a price.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd: Option<String>,
}

/// What the operator says, once, for every plan in the workspace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// The settings' schema.
    pub schema: String,
    /// The repository every plan is held to, `owner/name`.
    pub repo: String,
    /// `private` or `public`, as the operator states it.
    pub visibility: String,
    /// The GitHub API: `https://api.github.com`, or a server standing in for it.
    pub api: String,
    /// The environment variable holding the `authorization` header's value.
    pub github_credential: String,
    /// Who the person is; Reeve acts as `<principal>/agent:reeve`.
    pub principal: String,
    /// The model that writes plans.
    pub planner: ModelConfig,
    /// The model a plan may hold, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelConfig>,
    /// The most acts a warrant allows any one capability, whatever a plan proposes.
    pub max_writes: u64,
}

impl Config {
    /// The principal Reeve acts as.
    #[must_use]
    pub fn agent(&self) -> String {
        format!("{}/agent:reeve", self.principal)
    }
}

/// What a planner proposes beside its plan: the labels it may add or remove, and the
/// most acts it should make.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// The labels a plan may add or remove.
    #[serde(default)]
    pub labels: Vec<String>,
    /// The most acts it should make, if it says.
    #[serde(default)]
    pub writes: Option<u64>,
}

/// One approval: a routine, by its hash, under a warrant, by its hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    /// The plan's name.
    pub plan: String,
    /// The routine's hash.
    pub routine: String,
    /// The warrant's hash.
    pub warrant: String,
    /// Who approved it.
    pub by: String,
    /// When, in milliseconds since the Unix epoch.
    pub at_ms: u64,
    /// Whether the approval took `--accept-flows`.
    pub flows_accepted: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Approvals {
    schema: String,
    approvals: Vec<Approval>,
}

/// A workspace on disk.
#[derive(Clone, Debug)]
pub struct Workspace {
    /// The workspace's directory, absolute.
    pub dir: PathBuf,
}

impl Workspace {
    /// The workspace at `dir`, made absolute so every path handed to a run is.
    ///
    /// # Errors
    ///
    /// When the directory cannot be created or found.
    pub fn at(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
        let dir =
            std::fs::canonicalize(dir).with_context(|| format!("finding {}", dir.display()))?;
        Ok(Workspace { dir: plain(dir) })
    }

    fn config_path(&self) -> PathBuf {
        self.dir.join("reeve.json")
    }

    /// The operator's settings.
    ///
    /// # Errors
    ///
    /// When there are none yet, or they cannot be read.
    pub fn config(&self) -> Result<Config> {
        let path = self.config_path();
        let text = std::fs::read_to_string(&path).with_context(|| {
            format!(
                "no settings at {}: start with `reeve init --repo <owner/name>`",
                path.display()
            )
        })?;
        let config: Config =
            serde_json::from_str(&text).with_context(|| format!("reading {}", path.display()))?;
        if config.schema != "reeve.config.v0" {
            bail!("{} is not a reeve.config.v0", path.display());
        }
        Ok(config)
    }

    /// Write the operator's settings.
    ///
    /// # Errors
    ///
    /// When they cannot be written.
    pub fn save_config(&self, config: &Config) -> Result<()> {
        write(&self.config_path(), &serde_json::to_string_pretty(config)?)
    }

    /// A plan's directory, made if it is not there.
    ///
    /// # Errors
    ///
    /// When the name is not a plain name, or the directory cannot be made.
    pub fn plan_dir(&self, name: &str) -> Result<PathBuf> {
        let plain = !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !plain {
            bail!("`{name}` is not a plan's name: use letters, digits, `-`, and `_`");
        }
        let dir = self.dir.join("plans").join(name);
        std::fs::create_dir_all(&dir).with_context(|| format!("making {}", dir.display()))?;
        Ok(dir)
    }

    /// A plan's request, source, and proposed limits.
    ///
    /// # Errors
    ///
    /// When the plan has not been made, or a file cannot be read.
    pub fn plan(&self, name: &str) -> Result<(String, String, Limits)> {
        let dir = self.plan_dir(name)?;
        let request = std::fs::read_to_string(dir.join("request.txt")).with_context(|| {
            format!("no plan `{name}`: make it with `reeve plan {name} --request …`")
        })?;
        let source = std::fs::read_to_string(dir.join("plan.wy")).with_context(|| {
            format!("plan `{name}` has no plan.wy: its planning did not converge")
        })?;
        let limits = match std::fs::read_to_string(dir.join("plan.limits.json")) {
            Ok(text) => {
                serde_json::from_str(&text).with_context(|| format!("reading {name}'s limits"))?
            }
            Err(_) => Limits::default(),
        };
        Ok((request, source, limits))
    }

    fn approvals_path(&self) -> PathBuf {
        self.dir.join("approvals.json")
    }

    fn approvals(&self) -> Result<Approvals> {
        match std::fs::read_to_string(self.approvals_path()) {
            Ok(text) => Ok(serde_json::from_str(&text).context("reading approvals.json")?),
            Err(_) => Ok(Approvals {
                schema: "reeve.approvals.v0".into(),
                approvals: Vec::new(),
            }),
        }
    }

    /// The approval of this routine under this warrant, if there is one.
    ///
    /// # Errors
    ///
    /// When the approvals cannot be read.
    pub fn approval(&self, routine: &str, warrant: &str) -> Result<Option<Approval>> {
        Ok(self
            .approvals()?
            .approvals
            .into_iter()
            .find(|a| a.routine == routine && a.warrant == warrant))
    }

    /// Record an approval.
    ///
    /// # Errors
    ///
    /// When the approvals cannot be read or written.
    pub fn approve(&self, approval: Approval) -> Result<()> {
        let mut all = self.approvals()?;
        all.approvals
            .retain(|a| !(a.routine == approval.routine && a.warrant == approval.warrant));
        all.approvals.push(approval);
        write(&self.approvals_path(), &serde_json::to_string_pretty(&all)?)
    }
}

/// The next journal of a kind in a plan's directory — `preview-001.wyj`, then `-002`, and
/// so on — so that no run's journal is ever written over.
#[must_use]
pub fn next_journal(dir: &Path, kind: &str) -> PathBuf {
    (1u32..=999)
        .map(|n| dir.join(format!("{kind}-{n:03}.wyj")))
        .find(|path| !path.exists())
        .unwrap_or_else(|| dir.join(format!("{kind}.wyj")))
}

/// The ledger written beside a journal (M28): the same name, ending `.wyl`, so a run's
/// two records are found together.
#[must_use]
pub fn ledger_beside(journal: &Path) -> PathBuf {
    journal.with_extension("wyl")
}

/// The latest journal of a kind in a plan's directory, if there is one.
#[must_use]
pub fn latest_journal(dir: &Path, kind: &str) -> Option<PathBuf> {
    (1u32..=999)
        .map(|n| dir.join(format!("{kind}-{n:03}.wyj")))
        .take_while(|path| path.exists())
        .last()
}

/// Write a file as bytes, LF and all.
///
/// # Errors
///
/// When it cannot be written.
pub fn write(path: &Path, text: &str) -> Result<()> {
    std::fs::write(path, text.as_bytes()).with_context(|| format!("writing {}", path.display()))
}

/// A path without Windows' `\\?\` prefix, which other programs do not all accept.
fn plain(path: PathBuf) -> PathBuf {
    let text = path.display().to_string();
    match text.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path,
    }
}
