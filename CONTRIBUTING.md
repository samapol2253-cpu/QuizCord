# Contributing to RustCord

Thanks for wanting to help! Bug reports, ideas, fixes, Rencord plugins and pull requests are all
welcome. This page explains what RustCord cares about and what a change needs before it's
merged.

Please follow the [code of conduct](CODE_OF_CONDUCT.md). Security problems go through the
private form in [SECURITY.md](SECURITY.md), never into a public issue.

## Ways to help

- **Report a bug** with the [bug report form](https://github.com/VRonGitHub/RustCord/issues/new?template=bug_report.yml).
  The log file it asks for helps the most.
- **Point out a difference from Discord.** Anything that looks or behaves differently from
  Discord's web client is a bug too. A screenshot of both side by side is the best report.
- **Ask for a feature** with the [feature request form](https://github.com/VRonGitHub/RustCord/issues/new?template=feature_request.yml).
  Search the open issues first: a 👍 on an existing one helps more than a new one.
- **Fix something.** Issues labelled
  [good first issue](https://github.com/VRonGitHub/RustCord/labels/good%20first%20issue) and
  [help wanted](https://github.com/VRonGitHub/RustCord/labels/help%20wanted) are a good start.
- **Port a Vencord plugin** to [Rencord](#rencord-plugins).

For anything big, such as a new feature, a new dependency or a change across many files, open an
issue first, so nobody spends a weekend on something that can't be merged.

## Getting set up

The README's [Quick Start](README.md#quick-start) has the tools and commands for Windows, Linux
and macOS. The short version:

```sh
cargo run -- --demo        # simulated servers and messages, no account needed
cargo test --workspace     # the unit tests
cargo clippy --workspace   # lints
```

Use demo mode for UI work: it needs no account and comes with servers, channels, messages and
embeds to try things on. Debug builds also turn on the developer switches (`RUSTCORD_DEV_*`, `RUSTCORD_DUMP_*`).

Build failing? The README lists the [usual causes and their fixes](README.md#build-problems).

Every pull request is built and tested on Windows, Linux and macOS by GitHub Actions
([windows.yml](.github/workflows/windows.yml), [linux.yml](.github/workflows/linux.yml),
[macos.yml](.github/workflows/macos.yml)). A first pull request from a new contributor waits
until the maintainer approves its run.

## What RustCord cares about

**1. Light and fast.** Using less RAM and CPU than the official app is the whole point. Avoid
needless allocations, clones, polling and work done every frame that could be done once. If a
change could cost memory or CPU, measure before and after (Settings → Process Viewer, or
Task Manager) and put the numbers in the pull request.

**2. Looks and works like Discord.** Sizes, colours, icons, strings and behaviour are taken from
Discord's web client and rebuilt natively with egui. The interface is never a web page: the only
embedded browser is Discord's own login page (and its captcha), and it closes as soon as you're
in. For a UI change, attach screenshots of RustCord and of Discord's web client side by side.
Don't copy Discord's code; reimplement what it does.

**3. Private.** No telemetry, analytics or crash uploads. The token goes to discord.com only, and
never into logs, the cache or error messages. If a change contacts a new host, say why in the pull
request and add it to "Everything RustCord connects to" in the README.

**4. Blends in with the web client.** Discord flags clients that stand out, so requests should
match what the web client sends: the same endpoints, headers, payloads and pacing (see
`crates/discord/src/ratelimit.rs`). No automation, no self-bot features, no bulk actions. Test
changes with demo mode or ordinary use, never with loops or scripts against a real account:
Discord suspends accounts for that kind of traffic.

**5. Accessible.** New screens and settings should respect zoom, chat text size, High Contrast,
Reduced Motion and saturation. See [ACCESSIBILITY.md](ACCESSIBILITY.md).

**6. Clean code for strangers.** Match the style of the code around your change. Leave no dead
code, commented-out blocks, debug output, experiments or personal paths behind. Comments explain
*why*, not what. Logic that can be tested, such as parsing, markdown and permissions, gets a test.

## Wording

- RustCord's own text calls it "RustCord", never "we", "our" or "I". That covers the interface,
  docs, comments and release notes: "RustCord couldn't load this channel", not "We couldn't…".
- Text that exists in Discord uses Discord's exact wording. RustCord's own text is short and
  plain.
- British spelling, as in the rest of RustCord: colour, licence, favourite.

## Rencord plugins

The README's [Writing a plugin](README.md#rencord) shows the plugin API. A plugin lives in
`crates/rencord/src/plugins/` and is registered in `plugins::builtin()`.

- New plugins start switched off (`default_enabled: false`). Anything that relaxes a safety
  prompt, like AlwaysTrust, must stay off by default.
- A port keeps the Vencord plugin's name and, where they make sense, its settings, and sets
  `vencord_equivalent`.
- Credit yourself in `authors`, after "RustCord".
- Plugins don't send Discord requests the web client wouldn't send, and contact another host
  only when the user turns them on and the README lists it (like Translate's language downloads).
  Opening a page in the user's browser (like ReverseImageSearch does) is fine.
- Add the plugin to the Rencord table in the README.

## Pull requests

- One topic per pull request. Small ones are reviewed faster.
- Keep **Allow edits by maintainers** ticked: small fixes can then go straight onto your branch
  instead of another round of review.
- Pull requests are squash-merged, so the title becomes the commit message. Describe the change
  plainly, for example "MemberCount and PlatformIndicators Rencord plugins".
- Leave the version number and release notes alone; they change when a release is made.
- A new dependency needs a reason: download size and build time matter. Its licence must allow
  use in RustCord, and code adapted from other projects is credited in
  [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## Licence

RustCord is released under the [PolyForm Noncommercial License 1.0.0](LICENSE) (the voice crate
under MIT OR Apache-2.0, see its [NOTICE](crates/voice/NOTICE.md)). By opening a pull request you
agree that your contribution is released under the same licence as the code it changes.
