# Working on PIL / Dine

Follow [AGENTS.md](AGENTS.md) for repository rules, branch policy,
portable paths, program independence and verification requirements.

## No program-specific code

The shared engine and Dine remain program-independent; the binding rules
are in [AGENTS.md](AGENTS.md#pil-and-dine-are-program-independent-libraries).

Before continuing a task, inspect the actual Git status, current dev head,
relevant issues and source. Use the maintained [TODO](TODO.md),
[recent merges](RECENT.md) and [documentation index](docs/README.md)
for active work. Verify the current CLI/configuration against the checked-out
source or executable rather than copying an old command unquestioningly.

The previous continuation notes are preserved verbatim in
[the historical Claude handoff archive](docs/history/archive/CLAUDE_HANDOFF.md).
Those dated snapshots record the state at the time, not the current project
state or new instructions. The [development status log](docs/development/STATUS.md)
and [history index](docs/README.md#history-sources-and-handoff) identify
other dated records. Add new test evidence to the relevant documentation
or issue with date, revision, configuration and observed result.
