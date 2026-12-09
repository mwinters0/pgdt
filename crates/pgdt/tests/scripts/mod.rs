//! What a CLI integration test running a `scripts/` command needs: where the
//! scripts are, and `uv` to run them with.
//!
//! Apart from `common`, which every test declares, because `check.py
//! --affected` takes a test to read the paths its modules' literals name: only
//! a test declaring this module runs for a change under `scripts/`.

use std::path::{Path, PathBuf};
use std::process::Command;

/// `scripts/`, which is the working directory every `uv run` here needs.
pub fn scripts_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts")
}

/// **Failed, not skipped, when `uv` is absent.** `uv` is the one tool
/// `mise.toml` pins, and `mise install` is the remedy — which is the point of
/// pinning tools at all (`docs/design/roadmap.md`, "A test may assume the
/// tools `mise` pins"). A skip here is invisible in a green suite and takes
/// the guarded thing's only drift guard with it.
pub fn require_uv(guarding: &str) {
    let ok = Command::new("uv").arg("--version").output().is_ok_and(|o| o.status.success());
    assert!(
        ok,
        "`uv` is not runnable, so {guarding} cannot run. \
         `mise.toml` pins it: run `mise install`."
    );
}
