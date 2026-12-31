//! The handler names `yaadgaar hook` takes, as clap sees them (yaadgaar 700).
//!
//! CLAP NEVER DISPATCHES ON THIS. `main` reads `hook <name>` from the raw
//! arguments before clap exists, so an entry an older install left behind (a
//! retired handler name) still runs and allows. This enum exists so `--help`
//! and shell completion list the names a person can type, with what each does.
//! The registered set is [`crate::install::hooks::MANAGED_HOOKS`]; a test pins
//! the two together.

use clap::ValueEnum;

/// One handler that `yaadgaar install` registers.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum HookName {
    /// Event SessionStart: print the project's open tasks into the session
    /// before its first prompt. Reads the event's JSON on stdin.
    SessionStart,
    /// Event PreToolUse, tool TaskUpdate: write an agent's edit of a mirrored
    /// task back to yaadgaar before it lands. Reads the tool call's JSON on
    /// stdin. Exit 2 refuses the edit.
    TaskUpdate,
    /// Event TaskCompleted: write a task's completion back to yaadgaar.
    /// Reads the event's JSON on stdin. Exit 2 refuses it.
    TaskCompleted,
}

impl HookName {
    /// The name `settings.json` passes, as clap spells it.
    pub fn as_str(self) -> String {
        self.to_possible_value()
            .map(|v| v.get_name().to_string())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::hooks::MANAGED_HOOKS;

    #[test]
    fn the_names_clap_lists_are_the_names_install_registers() {
        let mut listed: Vec<String> = HookName::value_variants()
            .iter()
            .map(|v| v.as_str())
            .collect();
        let mut registered: Vec<String> =
            MANAGED_HOOKS.iter().map(|h| h.name.to_string()).collect();
        listed.sort();
        registered.sort();
        assert_eq!(listed, registered);
    }
}
