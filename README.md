<div align="center">

<img src="docs/social-preview.png" width="800" alt="QuizCord banner">

# QuizCord

**A lightweight, native Discord client for Windows, written in Rust.**<br>
No Electron, no browser engine: one small program that looks and feels like Discord.

<a href="https://github.com/samapol2253-cpu/QuizCord/releases">📦 Downloads</a> •
<a href="#highlights">⚡ Highlights</a> •
<a href="#showcase">✨ Showcase</a> •
<a href="#benchmarks">📊 Benchmarks</a> •
<a href="#quick-start">🛠️ Quick Start</a> •
<a href="#features">📋 Features</a> •
<a href="#rencord">🧩 Rencord</a> •
<a href="#architecture">🏗️ Architecture</a> •
<a href="#faq">❓ FAQ</a>

[![Release](https://img.shields.io/github/v/release/samapol2253-cpu/QuizCord?label=release&color=ff5c22)](https://github.com/samapol2253-cpu/QuizCord/releases)
[![Downloads](https://img.shields.io/github/downloads/samapol2253-cpu/QuizCord/total?color=3ba55c)](https://github.com/samapol2253-cpu/QuizCord/releases)
[![Stars](https://img.shields.io/github/stars/samapol2253-cpu/QuizCord?color=f0b232)](https://github.com/samapol2253-cpu/QuizCord/stargazers)
![Rust](https://img.shields.io/badge/rust-1.98%2B-dea584?logo=rust)
![UI](https://img.shields.io/badge/ui-egui%20%2F%20OpenGL-e67e22)
![Platform](https://img.shields.io/badge/platform-Windows-0078d6)
[![License](https://img.shields.io/badge/license-PolyForm%20Noncommercial-ed4245)](LICENSE)

<a href="https://buymeacoffee.com/vr_official"><img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" height="44" alt="Fund RustCord on Buy Me a Coffee"></a>

<sub>Donations fund RustCord's development.</sub>

<img src="docs/screenshots/chat.png" width="900" alt="RustCord showing a server's chat, channel list and member list">

</div>

> [!WARNING]
> RustCord is unofficial and not made or endorsed by Discord. Third-party clients are against
> Discord's Terms of Service and could get your account flagged. Use it at your own risk.

<a id="downloads"></a>
## 📦 Downloads

Everything is on the [Releases](https://github.com/VRonGitHub/RustCord/releases) page.
Only download RustCord from there. **RustCord has no official website yet:** sites that offer
it, such as rustcord.net, are fakes, and that one spreads malware.

Releases from 0.4.48 on can't be changed once published and come with GitHub's release
attestation, so with the [GitHub CLI](https://cli.github.com) you can check that a file is
exactly the one published here:

```sh
gh release verify-asset v<version> <file> -R VRonGitHub/RustCord
```

Betas (such as 0.4.50-beta.1) are GitHub pre-releases: early builds of the next version, which
can have bugs. An installed RustCord only updates to them with **Settings → About → Get beta
updates** on, and the next full release replaces a beta either way.

### 🪟 Windows

Windows 10 (1903 or newer) or Windows 11. No administrator rights needed.

#### Option 1 — The installer

Download **`RustCordSetup-<version>.exe`** from
[Releases](https://github.com/VRonGitHub/RustCord/releases/latest) and run it.

- The installer isn't code-signed, so SmartScreen may warn the first time: **More info → Run anyway**.
- RustCord then keeps itself up to date (turn that off in **Settings → About**). Running a newer
  installer updates it too, and your settings and login stay.
- To check your download against its `.sha256` file, in PowerShell:

  ```powershell
  (Get-FileHash -Algorithm SHA256 .\RustCordSetup-<version>.exe).Hash
  ```

#### Option 2 — Scoop

With [Scoop](https://scoop.sh), in PowerShell:

```powershell
scoop bucket add rustcord https://github.com/VRonGitHub/RustCord
scoop install rustcord/rustcord
```

Scoop keeps that copy up to date, with `scoop update rustcord`.

### 🐧 Linux (experimental)

Needs a 64-bit distribution from 2022 or newer (Ubuntu 22.04+, Debian 12+, Fedora 36+, Arch…).

#### Step 1 — Install WebKitGTK 4.1

The login page needs it:

```sh
sudo apt install libwebkit2gtk-4.1-0   # Ubuntu / Debian
sudo dnf install webkit2gtk4.1         # Fedora
sudo pacman -S webkit2gtk-4.1          # Arch
```

#### Step 2 — Install RustCord

Download **`RustCord-<version>-linux-x86_64.tar.gz`** from
[Releases](https://github.com/VRonGitHub/RustCord/releases/latest), unpack it and run
`install.sh`. It installs RustCord for your account only (no root) and adds it to your app menu:

```sh
tar -xzf RustCord-<version>-linux-x86_64.tar.gz
cd RustCord-<version>-linux-x86_64
./install.sh
```

- RustCord installed this way keeps itself up to date (turn that off in **Settings → About**).
- `./install.sh --uninstall` removes it again.
- To check your download first:

  ```sh
  sha256sum -c RustCord-<version>-linux-x86_64.tar.gz.sha256
  ```

#### On Arch: the AUR instead

Instead of steps 1 and 2, you can install
[`rustcord-bin`](https://aur.archlinux.org/packages/rustcord-bin), which a member of the
community packs from this download, with your AUR helper (it brings WebKitGTK along):

```sh
yay -S rustcord-bin
```

A copy from a package manager is updated by the package manager instead of by RustCord.

#### Good to know

- **Your login** is kept in your desktop's keyring (GNOME Keyring or KDE Wallet). Some desktops,
  such as Lubuntu's, don't run one: `install.sh` says so, and without one RustCord asks you to
  log in at every start. On Ubuntu/Debian this fixes it, after logging out and back in:

  ```sh
  sudo apt install gnome-keyring libpam-gnome-keyring
  ```

- **What works:** chat, voice and video calls, Go Live and nearly everything else. Spell checking,
  keybinds that work in other apps, the game overlay, the startup settings and video quests are
  Windows-only for now. On a Wayland desktop RustCord runs through XWayland.
- **The camera** (any Video4Linux webcam, `/dev/video*`) needs GStreamer's Good plugins:

  ```sh
  sudo apt install gstreamer1.0-plugins-good   # Ubuntu / Debian
  sudo dnf install gstreamer1-plugins-good     # Fedora
  sudo pacman -S gst-plugins-good              # Arch
  ```

  One app uses a webcam at a time: if it doesn't open, close the other one.
- **Go Live** asks your desktop which screen or window to share (its screen-sharing portal, with
  PipeWire) and needs GStreamer's PipeWire plugin:

  ```sh
  sudo apt install gstreamer1.0-pipewire   # Ubuntu / Debian
  sudo dnf install pipewire-gstreamer      # Fedora
  sudo pacman -S gst-plugin-pipewire       # Arch
  ```

  It encodes on NVIDIA (NVENC) and Intel or AMD (VA-API) graphics when GStreamer's plugins for
  them are installed (`gstreamer1.0-plugins-bad` on Ubuntu/Debian), and on the processor
  otherwise. On an X11 desktop it can also share a whole screen directly, with GStreamer's Good
  plugins. The stream's sound comes from your other applications through PulseAudio's client
  library (`libpulse0`, `pulseaudio-libs` or `libpulse`, which desktops install anyway, also with
  PipeWire); RustCord starts without it, and a share then has no sound. Options → Stream Audio
  in the Go Live window limits the sound to the applications you choose, also while you're live.
- **The tray icon:** RustCord has a notification-area icon, and closing the window leaves it
  running there, as Discord does (turn that off in System → General → Minimize RustCord to
  System Tray). KDE, XFCE and Cinnamon show the icon out of the box; on GNOME, install the
  AppIndicator extension first.
- Linux support is still new, so please [report problems](https://github.com/VRonGitHub/RustCord/issues).

### 🍎 macOS (experimental)

One app for Apple Silicon and Intel Macs, macOS 11 or newer.

#### Step 1 — Install RustCord

Download **`RustCord-<version>-macos-universal.dmg`** from
[Releases](https://github.com/VRonGitHub/RustCord/releases/latest), open it and drag RustCord
into Applications.

- RustCord in Applications keeps itself up to date (turn that off in **Settings → About**). One
  started straight from the disk image doesn't.
- To check your download first:

  ```sh
  shasum -a 256 -c RustCord-<version>-macos-universal.dmg.sha256
  ```

#### Step 2 — Allow the first start

RustCord isn't notarized by Apple, so macOS blocks the first start: try to open it once, then
choose **System Settings → Privacy & Security → Open Anyway**. Or in Terminal:

```sh
xattr -dr com.apple.quarantine /Applications/RustCord.app
```

#### Good to know

- After an update macOS may ask whether RustCord can use its saved login in your Keychain:
  **Always Allow**. It asks for the microphone in your first call.
- **What works:** chat, voice calls, Rich Presence and the unread badge on the Dock icon. Go Live
  screen sharing, video attachments, desktop notifications and spell checking aren't on macOS
  yet. The camera is experimental on macOS: turn it on in **Settings → Experimental → Cameras on
  macOS** (macOS asks for camera access the first time).
- macOS support is still new, so please [report problems](https://github.com/VRonGitHub/RustCord/issues).

<a id="highlights"></a>
## ⚡ Highlights

- 🪶 **Light:** one native process, idling around 50 MB of RAM in the background and well under 1% CPU.
- 🚀 **Fast:** your servers are on screen about a third of a second after you start it.
- 🎨 **Looks like Discord:** Discord's layout, icons, font, colours, Nitro gradient themes and menus, rebuilt natively.
- 🎙️ **Voice, video and Go Live:** calls with noise suppression and echo cancellation, camera, screen sharing up to 60 fps, soundboard.
- 🧩 **Rencord:** a built-in mod system with ports of popular Vencord plugins, plus Vencord/BetterDiscord themes.
- 🔒 **Private:** no telemetry, no tracking calls, your token stays in your system's credential store.
- 🖥️ **Windows, Linux and macOS:** a Windows installer (or Scoop), and experimental Linux and macOS builds.

<a id="showcase"></a>
## ✨ Showcase

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/themes.png" alt="The same chat in four Nitro colour themes"><br><sub><b>Every Nitro colour theme</b>: Chroma Glow, Neon Nights, Hexagon, Sunset and more</sub></td>
    <td width="50%"><img src="docs/screenshots/process-viewer.png" alt="The Process Viewer"><br><sub><b>Process Viewer:</b> see exactly what RustCord uses</sub></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/emoji-picker.png" alt="The emoji picker"><br><sub><b>Emoji, GIF and sticker pickers</b> with search and favourites</sub></td>
    <td>
      <img src="docs/screenshots/profile.png" width="48%" alt="A profile card">
      <img src="docs/screenshots/message-menu.png" width="40%" alt="The message menu"><br>
      <sub><b>Profile cards and message menus</b> laid out like Discord's</sub>
    </td>
  </tr>
</table>

<sub>Screenshots are from demo mode (`--demo`), which runs with simulated servers and no account.</sub>

<a id="benchmarks"></a>
## 📊 Benchmarks

Measured with RustCord 0.4.36 (release build) on Windows 11, logged in to a real account:

| | RustCord |
| --- | --- |
| Processes | **1** (plus WebView2 only while you log in) |
| RAM, idle in the background | **~50 MB** working set, ~250 MB private |
| CPU, idle | **0.2–1 %** of one core |
| Account on screen after start | **~0.35 s** |
| Installer download | **~60 MB** (the programs are stored uncompressed, so antivirus programs see what they are) |

The official app and Electron-based clients run a full Chromium browser with several processes.
Compare them yourself in Task Manager, or open RustCord's **Settings → Process Viewer**, which
shows what RustCord uses, live.

<a id="quick-start"></a>
## 🛠️ Quick Start (build from source)

RustCord builds on Windows with Rust 1.98 or newer and the MSVC toolchain (Rust's default there).

### Step 1 — Install the tools

Once, in PowerShell:

```powershell
winget install -e --id Rustlang.Rustup
winget install -e --id Git.Git
winget install -e --id Kitware.CMake
winget install -e --id LLVM.LLVM
winget install -e --id NASM.NASM
winget install -e --id Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

- [Rust](https://rustup.rs). Already have it? Run `rustup update`.
- [Git](https://git-scm.com), to get the code.
- [CMake](https://cmake.org), which builds Opus, the voice codec, and BoringSSL. The copy that
  comes with the Build Tools isn't enough: the build only finds the one in a full Visual Studio.
- [LLVM](https://llvm.org) and [NASM](https://nasm.us), for BoringSSL: the TLS library that
  RustCord's connection to Discord is made with, so that it looks like the browser it names. LLVM
  gives its Rust bindings (libclang), NASM its assembly.
- The [Visual Studio C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)
  with the "Desktop development with C++" workload: Rust links with them, and they compile Opus
  and OpenH264. Visual Studio with that workload works too.

NASM's installer doesn't add it to PATH, so add it (it installs for your user, in
`%LOCALAPPDATA%\bin\NASM`; older versions in `%ProgramFiles%\NASM`):

```powershell
[Environment]::SetEnvironmentVariable("Path", [Environment]::GetEnvironmentVariable("Path", "User") + ";$env:LOCALAPPDATA\bin\NASM", "User")
```

Then open a new terminal, so it finds them. These should all answer:

```powershell
cargo --version
cmake --version
nasm -v
```

NASM also gives OpenH264, the software video codec for Go Live and cameras, its fast assembly.

### Step 2 — Get the code and run it

```powershell
git clone https://github.com/VRonGitHub/RustCord.git
cd RustCord
cargo run --release -- --demo   # demo with simulated servers, no account needed
cargo run --release             # log in with your Discord account
```

The first build compiles about 490 crates: 7 minutes on a 6-core Intel i5-8400, and about 2 GB
in `target`. Later ones only rebuild what changed. The program ends up in
`target\release\rustcord.exe`, which you can run directly from then on.

### Step 3 — Build the installer (optional)

`build-installer.cmd` builds everything in release mode and writes
`dist\RustCordSetup-<version>.exe` with its `.sha256`:

```powershell
.\build-installer.cmd
```

<details>
<summary><b>Building on Linux</b></summary>

Install Rust with [rustup](https://rustup.rs) (distributions' own Rust packages are often older
than 1.98), Git and the development libraries:

```sh
# Ubuntu 22.04+ / Debian 12+
sudo apt install build-essential pkg-config cmake nasm clang libclang-dev libwebkit2gtk-4.1-dev libgtk-3-dev \
  libasound2-dev libdbus-1-dev libxdo-dev libpulse-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev
# Fedora
sudo dnf install gcc gcc-c++ pkgconf-pkg-config cmake nasm clang-devel webkit2gtk4.1-devel gtk3-devel \
  alsa-lib-devel dbus-devel libxdo-devel pulseaudio-libs-devel gstreamer1-devel gstreamer1-plugins-base-devel
# Arch
sudo pacman -S --needed base-devel cmake nasm clang webkit2gtk-4.1 gtk3 alsa-lib dbus xdotool libpulse \
  gstreamer gst-plugins-base
```

Then build it, and pack it if you like:

```sh
cargo run --release -- --demo         # try it straight away
cargo build --release                 # the program: target/release/rustcord
sh packaging/linux/package.sh         # dist/RustCord-<version>-linux-x86_64.tar.gz
```

`.github/workflows/linux.yml` is the exact recipe GitHub uses for the releases, on Ubuntu 22.04.

</details>

<details>
<summary><b>Building on macOS</b></summary>

Install Rust with [rustup](https://rustup.rs), Git, the Xcode Command Line Tools and CMake (on
an Intel Mac optionally NASM too, for OpenH264's fast assembly):

```sh
xcode-select --install
brew install cmake
brew install nasm   # optional, Intel Macs only
```

Then build it:

```sh
cargo run --release -- --demo         # try it straight away
cargo build --release                 # the program: target/release/rustcord
```

`packaging/macos/package.sh` turns an Apple Silicon and an Intel build into
`dist/RustCord-<version>-macos-universal.dmg`; `.github/workflows/macos.yml` is the exact recipe
GitHub uses for the releases, and starts the app on a Mac to check it.

</details>

<details>
<summary><b>Good to know</b></summary>

- `cargo test --workspace` runs more than 800 unit tests.
- `cargo run` and `cargo build` at the root are about RustCord itself; the Windows installer is
  built only by `build-installer.cmd` (or `-p rustcord-setup`).
- A build from source has no RustCord badge registry unless you give it one: set
  `RUSTCORD_REGISTRY_URL` to its address before building (`server/README.md` explains how to run
  your own). Everything else works the same.
- Debug builds (`cargo run` without `--release`) work but are slower, and they enable the
  developer switches (`RUSTCORD_DEV_*`, `RUSTCORD_DUMP_*`); release builds compile those out
  unless you pass `--features dev-hooks`.

</details>

<a id="build-problems"></a>
<details>
<summary><b>If the build fails</b></summary>

- **"is `cmake` not installed?"**: CMake is missing, or the terminal was open before it was
  installed. Install it (step 1) and open a new terminal.
- **"linker `link.exe` not found"**: the Build Tools are missing the "Desktop development with
  C++" workload. Add it in the Visual Studio Installer (**Modify**).
- **A package "requires rustc 1.98"** (or newer): your Rust is older. Run `rustup update`.
- **btls-sys: "Unable to find libclang"** or **"No CMAKE_ASM_NASM_COMPILER could be found"**:
  LLVM or NASM is missing (step 1), or the terminal was open before they were installed. On
  Windows, NASM must be on PATH (step 1's last line); `LIBCLANG_PATH` can point at LLVM's `bin`
  folder if it lives somewhere else.
- **Windows, with a `-gnu` toolchain** (`rustup show` lists `x86_64-pc-windows-gnu`): RustCord is
  built with MSVC. `rustup default stable-msvc` switches to it.
- **Linux, "The system library `…` required by crate `…` was not found"**: one of the development
  libraries above is missing; the message names it (`webkit2gtk-4.1`, `gtk+-3.0`, `alsa`…).
- **NASM installed after a first build**: OpenH264 isn't rebuilt by itself. Run
  `cargo clean --release -p openh264-sys2` once.
- **Out of disk space**: the build fills `target` (about 2 GB for a release build; debug builds and tests add their own). `cargo clean`
  empties it.

Still stuck? [Report it](https://github.com/VRonGitHub/RustCord/issues/new?template=bug_report.yml)
(area "Building from source") with the end of the build's output.

</details>

<a id="features"></a>
## 📋 Features

<details open>
<summary><b>💬 Chat</b></summary>

- Live messages with resume and reconnect; history loads as you scroll up and keeps your place
- Sending, replies (with a ping toggle), editing (↑ edits your last message), deleting, typing indicators
- Discord markdown: bold, italics, underline, strike, spoilers, quotes, lists, headings, subtext,
  masked links, mentions, custom emoji, `<t:…>` timestamps, and code blocks highlighted in
  Discord's colours (Rust, JS/TS, Python, the C family, Lua, shell, SQL, JSON/YAML/TOML, CSS, diff, HTML)
- Images, files, embeds, stickers, forwarded messages, polls, and an audio player for attachments
- Emoji (Twemoji, jumbo emoji), reactions, and emoji, GIF and sticker pickers
- Uploads by button, drag and drop or paste (screenshots, copied pictures and files); pasted text
  too long for one message goes as message.txt
- Discord's message menu and hover toolbar (hold Shift for its extra buttons and a Delete that
  doesn't ask), the red NEW line and the "new messages since…" bar
- Inbox (Ctrl + I): Unreads, Mentions, Bookmarks, Reminders and Scheduled messages
- Videos play in the chat; Discord's media viewer, text-file previews and sensitive-media filters
- Search with Discord's Filters window, sort, history and DM search; keyboard navigation of
  messages (Tab in the message box) and Discord's shortcuts (Ctrl + / lists them)
- Forum channels, threads and the Threads list

</details>

<details>
<summary><b>🏠 Servers, DMs and friends</b></summary>

- Servers with folders, categories and per-channel permission checks, so hidden channels stay hidden
- Favorites, Stage channels, Discover, Events, Server and Channel Settings, Mod View, onboarding,
  membership applications, and apps: the App Directory and apps' commands in message and user menus
- Several accounts: Switch Accounts in the account menu
- DMs and group DMs, unread state and mention badges synced with Discord
- Friends page (online, all, pending, blocked), quick switcher, invites, muting and notification levels
- Remembers where you were in every server and chat, also after a restart
- Desktop notifications, and a tray icon: closing the window leaves RustCord running there, as in
  Discord (System → General → Minimize RustCord to System Tray)
- Opens on the monitor, at the place and size it was closed at (Windows)

</details>

<details>
<summary><b>🎙️ Voice and video</b></summary>

- Voice channels and calls: mute, deafen, devices, volumes, Voice Isolation (noise suppression),
  echo cancellation (WebRTC's AEC3), ping stats and automatic rejoin
- Per-person volume (0–200 %) and local mute, plus server mute, deafen and disconnect with permissions
- Camera video in calls
- Go Live: share a screen or window at 720p, 1080p, 1440p or source quality, at 15, 30 or 60 fps
  as far as your Nitro or the server's boosts allow, with audio
  (Windows 10 version 2004 or newer, or Linux with PulseAudio or PipeWire); watch other people's
  streams, up to four at once, each playing in its tile, or one on the stage with the call below it
- Soundboard: every server's sounds and Discord's, and you hear the ones others play
- Push to Talk, and Toggle Mute / Toggle Deafen keybinds that work in any app, also on Mouse 4,
  Mouse 5 or the middle button; an in-game voice overlay (both Windows)
- End-to-end encrypted calls (Discord's DAVE protocol)

</details>

<details>
<summary><b>👤 Profiles and presence</b></summary>

- Profile cards and full profiles: banners, badges, pronouns, bios, roles, mutual friends and servers, connections
- Names in role colours, role icons, server tags, avatar decorations, nameplates
- Statuses, custom statuses and activities; set your own from the account menu
- Rich Presence: games that support Discord's RPC show up as your activity
- Spotify: see what friends are playing, a Spotify controller and Listen Along
- Profile editor for your main and server profiles (Settings → Profiles); Settings → Account →
  Account Standing; Settings → Nitro

</details>

<details>
<summary><b>🎨 Look and feel</b></summary>

- Discord's Light, Ash, Dark and Onyx themes, your account's Nitro client theme, every Nitro
  gradient preset, and RGB, whose colours go round the hue wheel
- UI Themes (Settings → Appearance): Classic, Discord's look, or macOS, with a see-through window
  (Windows 11), a Dock-like server list and rounder controls
- Discord's font (gg sans), icons and layout sizes, including a resizable sidebar
- RustCord's menus and settings in all 32 of Discord's languages, following your account's
  language (Settings → Language & Time)
- Vencord and BetterDiscord themes, a themes folder and wallpapers through [Rencord](#rencord)

</details>

Not yet: Activities (Discord's apps played together in a call).

<a id="rencord"></a>
## 🧩 Rencord

Rencord is RustCord's own client-mod system, inspired by Vencord. Vencord plugins patch Discord's
web code, which RustCord doesn't have, so they can't run as they are. Rencord gives plugins
native hooks at the same points instead, and popular plugins are ported to them by hand.

| Plugin | Vencord equivalent | What it does |
| --- | --- | --- |
| MessageLogger | MessageLogger | Keeps deleted messages (red text or overlay) and shows edit history. Ignore lists for users, channels and servers. |
| ClearURLs | ClearURLs | Strips tracking parameters (`utm_*`, `fbclid`, `si`, Amazon `/ref=`, …) from links before they're sent. Custom rules supported. |
| MessageSelect | (none) | Hold Ctrl + Shift and click messages to check them off, then Ctrl + C copies them all; Esc clears. |
| SilentTyping | SilentTyping | Others don't see "is typing…" from you. |
| NoReplyMention | NoReplyMention | Replies start with "@" off, so they don't ping the author unless you turn it on. Ignore list for channels. |
| TextReplace | TextReplace | Your own `find => replace` rules, run on your messages before they're sent (and edits, if you like). |
| SendTimestamps | SendTimestamps | Write `HH:MM` in a message and it becomes a live Discord timestamp for today, or tomorrow if the time has passed. |
| MemberCount | MemberCount | How many people a server has, and how many are online, in its server-list tooltip and at the top of the member list. |
| PlatformIndicators | PlatformIndicators | Which devices people are on (desktop, mobile, web or console), beside their names in the member list, DMs and chat. |
| AnonymiseFileNames | AnonymiseFileNames | Files you upload get a new name (random letters, one you choose, or the time), keeping the extension and spoiler mark. |
| Unindent | Unindent | Code blocks you send or edit lose the indentation every line shares. |
| ReverseImageSearch | ReverseImageSearch | "Reverse Image Search" in a picture's message menu opens it in Google Lens, Yandex, TinEye, Bing, SauceNAO or IQDB. |
| Translate | Translate | "Translate" on a message's hover bar or menu shows its text in your language, in place of the original and marked as translated, or under it (a setting). It is translated on your PC with Firefox's offline models: no message goes to a translation service. Each language is downloaded once (about 25 MB). |
| SilentMessageToggle | SilentMessageToggle | While it's on, your messages go out silently, like `@silent`. |
| ReadAllNotificationsButton | ReadAllNotificationsButton | "Read All" under Home marks every server as read. |
| ShowMeYourName | ShowMeYourName | Usernames beside (or instead of) nicknames in chat. |
| TypingIndicator | TypingIndicator | Dots after a channel's name while someone types in it; who, in the tooltip. |
| CallTimer | CallTimer | "Connected for 1:02:03" in the Voice Connected panel. |
| Dock | (none) | The server list magnifies under the pointer like macOS's Dock, in any UI theme (the macOS UI theme has it on already). |
| AlwaysTrust | AlwaysTrust | Links to other sites open without the "Leaving RustCord" prompt. Off unless you switch it on. |
| NoBlockedMessages | NoBlockedMessages | Messages from people you've blocked (and, if you like, ignored) aren't shown, and don't count as missed. |
| BetterNsfwTag | (none) | An NSFW badge after the name of age-restricted channels. |
| GameActivityToggle | GameActivityToggle | A button beside Mute and Deafen that turns "Share my activity" on and off. |
| BetterFolders | BetterFolders | An open folder's servers get a column of their own beside the server list, plus rules for when folders open and close. |
| NoPendingCount | NoPendingCount | No count badges for incoming friend requests and message requests (each can be kept). |
| BetterGifPicker | BetterGifPicker | The GIF picker opens on your favourite GIFs instead of the trending page. |
| ShowHiddenChannels | ShowHiddenChannels | Channels you can't see stay in the channel list with a lock; opening one shows a lock screen. Only what Discord already sent is used, nothing is fetched. |
| FakeNitro | FakeNitro | Server emoji and stickers you can't use go out as links to their pictures (animated stickers as a GIF made on your PC; Lottie ones can't be faked), and such links are drawn as the real thing. Every Go Live resolution and frame rate can be picked; Discord still sets the bitrate. Others see links. |

Plugins are switched on and configured in **⚙ → Rencord Plugins**, which has a search box.
MessageLogger and ClearURLs start on; the rest start off. A plugin that crashes is turned off
instead of taking RustCord down.

**Themes:** ⚙ → **Themes** takes a Vencord/BetterDiscord theme URL or a local `.css` file, plus
QuickCSS, and lists the `.css` files in RustCord's themes folder (Open Themes Folder, Add a Theme
File…, or drop one onto the page), one switched on at a time. Rencord follows a theme's `@import`s
(https only), resolves its CSS variables (ClearVision's and CSS's relative colours too) and maps
its colours onto RustCord. A wallpaper the theme names (`--background-image`, https only) shows
behind see-through panels, with a Transparency slider. The font a theme names (`font-family` on
`*`, `body` or `:root`, or `--font-primary` / `--font-code`) is used when it's installed on the
PC; layout rules don't carry over.

<details>
<summary><b>Writing a plugin</b></summary>

Implement `rencord::Plugin` in `crates/rencord/src/plugins/` and register it in
`plugins::builtin()`. Every hook has a no-op default:

```rust
pub struct NoReplyMention;

impl Plugin for NoReplyMention {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "NoReplyMention",
            name: "NoReplyMention",
            description: "Don't ping people when replying.",
            authors: &["you"],
            vencord_equivalent: Some("NoReplyMention"),
            default_enabled: false,
        }
    }

    fn before_send(&mut self, _cx: &Cx, msg: &mut OutgoingMessage) -> bool {
        if msg.message_reference.is_some() {
            msg.allowed_mentions = Some(AllowedMentions {
                parse: vec!["users".into(), "roles".into(), "everyone".into()],
                replied_user: false,
            });
        }
        true // return false to cancel sending
    }
}
```

Hooks: `before_send`, `before_edit`, `message_create`, `message_update`, `message_delete`,
`typing`, `reply_mention`, `message_actions` / `run_message_action` (the context menu, and the
hover bar with `hover_bar`), `start` and `stop`. Settings are declared with
`SettingDef::{bool, text, number, select}` and RustCord draws their UI.

</details>

<a id="privacy"></a>
## 🔒 Privacy and security

- **Logging in** happens on Discord's own login page (password, 2FA, captcha, QR code, passkey),
  shown in an embedded browser (WebView2 on Windows, WebKitGTK on Linux, WebKit on macOS) and
  closed as soon as you're in. What the page asks of Discord's API, RustCord sends for it on
  its own connection, so the session token goes straight to RustCord and never to the page.
  RustCord keeps it in Windows Credential Manager, your Linux desktop's keyring or the macOS
  Keychain, and only ever sends it to discord.com.
- **No telemetry:** RustCord sends none and doesn't call Discord's tracking endpoints.
- **Blending in:** it presents itself to Discord as Discord's own web client, and paces its
  requests like it, because clients that stand out risk being flagged by Discord's anti-spam.
  That includes your PC's language and time zone, which Discord's login page sends anyway: a
  login that changes them a second after sign-in is one Discord ends.
- **Local data:** so your account opens instantly, a snapshot of it (servers, channels, DMs,
  friends, read states; never the token) and the newest messages of recently opened channels
  are kept in `%LOCALAPPDATA%\RustCord`, encrypted for your Windows account, and deleted when
  you log out. On Linux they're in `~/.cache/rustcord`, on macOS in
  `~/Library/Caches/dev.RustCord.RustCord`, in a folder only your user can open, but not
  encrypted there yet.

<details>
<summary><b>Everything RustCord connects to</b></summary>

- discord.com and Discord's CDN
- jsDelivr, for the Twemoji images (it sees your IP address and which emoji are drawn)
- the hosts of images, link previews and media players in messages (YouTube, Spotify, Twitch,
  Tenor and so on), as Discord's own client does, and hCaptcha or Cloudflare Turnstile
  (challenges.cloudflare.com) when Discord asks for a captcha
- any theme URL you enter, and the stylesheets (`@import`) and wallpaper a theme names (https only)
- Spotify's Web API, for the Spotify controller and Listen Along, with the Spotify token
  Discord keeps for your connected account
- the RustCord registry, **only if you turn on** Settings → Data & Privacy → **Show that I use
  RustCord** (off by default). RustCord then says hello every few minutes with a SHA-256 of
  your user ID, which is what the RustCord badge is made from, and asks about the profiles you
  open in the same form. The registry stores no IDs, but anyone who already knows an ID can ask
  whether that person uses RustCord and when they were last seen.
- GitHub (api.github.com and its release downloads), for automatic updates: an installed
  RustCord (from the Windows installer, Linux's `install.sh`, or in Applications on a Mac) asks
  for the latest release (with Get beta updates on, the list of releases, betas included) a
  minute after it starts and every 6 hours, unless you turn off Update automatically in
  Settings → About. A copy that wasn't installed asks only once Check for new versions is
  switched on there (off by default). It sends nothing about you or your account.
- Mozilla's download server (firefox-settings-attachments.cdn.mozilla.net), **only if you turn on**
  the Translate plugin, the first time you translate from or into a language: it downloads that
  language's Firefox Translations model, which RustCord checks against the SHA-256 built into it.
  The server sees your IP address and which language; messages are translated on your PC and
  never sent.

</details>

<details>
<summary><b>💾 What the installer does</b></summary>

It installs for your Windows account only, without administrator rights, into
`%LOCALAPPDATA%\Programs\RustCord`, with a Start menu shortcut, an optional desktop shortcut and
an entry in **Settings → Apps → Installed apps**. A newer installer updates RustCord in place
and keeps your settings and login; it warns before replacing a newer version with an older one.

Its first page shows where it installs (**Change** picks another folder, with the space it needs
and what is free) and has switches for the desktop shortcut and **Automatic updates** (on by
default; also under **Settings → About**). An installed RustCord then looks for a new release on GitHub a minute
after it starts and every 6 hours, downloads its installer, checks it against the published
SHA-256 and installs it silently for the next start; a green **Update Ready!** button in the title
bar restarts into it.

Uninstalling removes the program, its shortcuts and its Installed apps entry. Your settings and
login stay unless you tick **Also delete my settings, cache and saved login**.

For scripts, these install and uninstall silently:

```powershell
RustCordSetup.exe /S [--dir <folder>] [--no-desktop] [--no-launch] [--auto-update | --no-auto-update]
rustcord-uninstall.exe /S [--delete-data]
```

</details>

<a id="architecture"></a>
## 🏗️ Architecture

| Folder | What's in it |
| --- | --- |
| `apps/rustcord` | The desktop app: UI (egui), account store, background network thread, demo mode |
| `apps/setup` | The Windows installer and uninstaller |
| `packaging/linux` | The Linux package: desktop entry, install script, packing script |
| `packaging/macos` | The macOS app bundle and .dmg, and the smoke test GitHub runs on it |
| `packaging/winget`, `bucket` | The winget manifests and the Scoop bucket, which `package-managers.yml` brings up to date for every release |
| `crates/discord` | Discord's data models, REST client with rate-limit pacing, gateway |
| `crates/voice` | Voice calls, camera and Go Live, with end-to-end encryption |
| `crates/rencord` | Plugin API, built-in plugins and the theme translator |
| `crates/vendor` | egui's window loop, renderer and text engine, patched so text looks as it does in Chrome and a frame that changes nothing isn't drawn |
| `server` | The optional registry behind the RustCord badge (a Cloudflare Worker) |

<a id="faq"></a>
## ❓ FAQ

<details>
<summary><b>Can I get banned for using RustCord?</b></summary>

Any third-party client is against Discord's Terms of Service, so it's possible. RustCord does
what it can to look like Discord's own web client: the same identity, the same request pacing
and no automation. It can't make guarantees, though.

</details>

<details>
<summary><b>Is my token safe?</b></summary>

You log in on Discord's own page. RustCord stores the token in Windows Credential Manager (on
Linux, your desktop's keyring; on macOS, the Keychain), sends
it only to discord.com, never writes it to its logs or cache, and has no server of its own that
ever sees it.

</details>

<details>
<summary><b>Does it run on macOS or Linux?</b></summary>

Both, as experimental builds (see [Downloads](#downloads)), macOS on Apple Silicon and Intel.
Everything but, on macOS, Go Live screen sharing, video attachments, desktop notifications and
spell checking for now. On macOS the camera can be tried as an experiment (Settings → Experimental
→ Cameras on macOS).

</details>

<details>
<summary><b>There's a black bar at the top and clicks land below the pointer</b></summary>

Some older graphics drivers (often Intel HD Graphics on Windows) draw a window without Windows'
frame in the wrong place. RustCord checks for this when it starts and switches to Windows' own
title bar by itself; you can also switch it in Settings → System → Use Windows' Title Bar.

</details>

<details>
<summary><b>Can I use my Vencord plugins?</b></summary>

Not directly. Vencord plugins patch Discord's web code, which RustCord doesn't have. Popular
ones are ported to [Rencord](#rencord) by hand, and Vencord/BetterDiscord themes work for colours.

</details>

<details>
<summary><b>Why does it look exactly like Discord?</b></summary>

That's the point: the same Discord you know, without the browser underneath. Sizes, colours,
icons and behaviour are taken from Discord's web client and rebuilt natively.

</details>

## 🤝 Contributing

Bug reports, ideas and pull requests are welcome: open an
[issue](https://github.com/VRonGitHub/RustCord/issues) to start. Before a pull request, please run:

```sh
cargo test --workspace
cargo clippy --workspace
```

By contributing you agree that your contribution is released under the project's licence.

Found a security problem? Please [report it privately](https://github.com/VRonGitHub/RustCord/security/advisories/new)
instead of opening an issue (see [SECURITY.md](SECURITY.md)).

## ⭐ Star History

<a href="https://star-history.com/#VRonGitHub/RustCord&Date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=VRonGitHub/RustCord&type=Date&theme=dark">
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=VRonGitHub/RustCord&type=Date">
    <img alt="Star history of RustCord" src="https://api.star-history.com/svg?repos=VRonGitHub/RustCord&type=Date">
  </picture>
</a>

## 📜 License

RustCord is released under the [PolyForm Noncommercial License 1.0.0](LICENSE):

- ✅ Use it, change it and share it for free, for anything noncommercial.
- ✅ Credit is required: every copy and every project built on RustCord's code must keep this line:
  `Required Notice: Copyright (c) 2026 VRonGitHub (https://github.com/VRonGitHub/RustCord)`
- ❌ No commercial use: you may not sell RustCord or a version of it, or use it to make money.

The voice crate (`crates/voice`) is adapted from an MIT-licensed project and stays under
MIT OR Apache-2.0 (see its [NOTICE](crates/voice/NOTICE.md)). Third-party code and assets keep
their own licences: see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). Discord's name, logo,
artwork and fonts belong to Discord Inc. and its licensors and aren't covered by RustCord's licence.

<div align="center">
<sub>Made with 🦀 and Rust. Not affiliated with Discord Inc.</sub>
</div>
