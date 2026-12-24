## What this changes

<!-- A sentence or two. If it fixes an issue, write "Fixes" and the issue number. -->

## How it was tested

<!--
Which platform(s), demo mode or a real account, and the steps you took.
UI change: screenshots of RustCord next to Discord's web client.
Could it cost RAM or CPU? Numbers before and after (Settings → Process Viewer).
-->

## Checklist

- [ ] `cargo test --workspace` passes and `cargo clippy --workspace` adds no warnings
- [ ] It looks and behaves like Discord's web client, or this pull request says why not
- [ ] Requests to Discord match what the web client sends; no automation or bulk actions
- [ ] No telemetry; any new host is explained and listed in the README; the token only goes to discord.com
- [ ] No leftover debug code, commented-out code, personal paths or private data
- [ ] RustCord's own text calls it "RustCord", not "we" or "our"
- [ ] New Rencord plugins are off by default and added to the README's plugin table
- [ ] I agree that this contribution is released under the project's licence (see [CONTRIBUTING.md](https://github.com/VRonGitHub/RustCord/blob/main/CONTRIBUTING.md#licence))
