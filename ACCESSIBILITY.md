# Accessibility

RustCord should be usable by everyone who can use Discord, and it offers the accessibility
settings Discord's own app has. This page says what works today, what doesn't yet, and how to
report a barrier.

## What RustCord offers

**Settings → Accessibility**, with Discord's options:

- **Text:** chat text size (12–24 px), always underlined links, and switching off people's
  decorative display-name fonts
- **Density:** compact, default or spacious lists; compact message display; the space between
  message groups
- **Colour and contrast:** a saturation slider (optionally for role colours too), High Contrast
  mode, role colours in names, as a dot or not at all, and ✓ / ✕ icons in switches
- **Reduced Motion:** stops GIFs, animated emoji and avatars, and other moving effects; the
  slide-and-fade of menus and dialogs can be switched off on its own
- **Image descriptions:** pictures that were given a description get an ALT tag to read it
- **Speak Message:** right-click a message to hear it read aloud, at an adjustable speed (the
  system voice on Windows, `say` on macOS, speech-dispatcher's `spd-say` on Linux)
- **Pop-up messages** stay on screen for at least as long as you choose (5–60 s)

Elsewhere:

- **Zoom** from 50 to 200 % in Settings → Appearance, or with Ctrl + `+`, Ctrl + `−` and
  Ctrl + `0` (⌘ instead of Ctrl on macOS, here and below)
- **Themes:** Discord's Light, Ash, Dark and Onyx, Nitro colour themes, and your own colours
  through Vencord or BetterDiscord themes (⚙ → Themes)
- **Keyboard shortcuts:** Ctrl + K quick switcher, Ctrl + F search, Ctrl + `,` settings,
  Alt + ← / → back and forward (⌘ + `[` / `]` on macOS), Ctrl + Shift + M mute, Ctrl + Shift + D deafen, ↑ to edit your
  last message, and more. Ctrl + `/` lists them all. Custom keybinds, including push to talk,
  are under System → Custom Keybinds. On Windows, Toggle Mute and Toggle Deafen can also be
  Mouse 4, Mouse 5 or the middle button.
- **Sounds:** every notification and call sound can be switched off on its own

## Known limitations

- **Screen readers can't read most of RustCord yet.** RustCord draws its own interface (egui on
  OpenGL) instead of using the system's controls or a browser, and its controls aren't labelled
  for assistive technology yet. Narrator, NVDA, JAWS, Orca and VoiceOver therefore see little
  beyond the window. This is the biggest gap. Speak Message can read single messages aloud in the
  meantime.
- **Keyboard navigation is incomplete.** The shortcuts above work, and in the chat, Tab in the
  message box starts Discord's message navigation (↑ / ↓, E edit, R reply, + react…), but moving
  through every button, list and menu with Tab and the arrow keys doesn't yet, so some things
  still need a mouse.
- **Following system settings works on Windows only.** There, Reduced Motion can follow
  "Animation effects", High Contrast can follow Windows' contrast themes, and the theme can follow
  light and dark mode. On Linux and macOS, set them in RustCord.
- **The system's text size setting isn't followed.** RustCord scales with the display, but not
  with a separate system text size; use Zoom or chat text size instead.
- **The login page is Discord's.** It's Discord's own web page in an embedded browser, so its
  accessibility is Discord's, not RustCord's.

## Supported environments

Windows 10 (1903 or newer) and Windows 11; Linux on X11, or Wayland through XWayland
(experimental); macOS 11 or newer (experimental). Most testing happens on Windows with a mouse and
keyboard.

## Report a barrier

Open a [bug report](https://github.com/VRonGitHub/RustCord/issues/new?template=bug_report.yml)
and choose **Accessibility** as the area. Say what you were trying to do, what got in the way, and
which assistive technology you use, if any (a screen reader, magnifier, voice control, switch
access…). Barriers are treated as bugs, not as feature requests.
