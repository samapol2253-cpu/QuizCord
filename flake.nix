{
  description = "RustCord - a Discord client written in Rust";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (s: f nixpkgs.legacyPackages.${s});
    in {
      packages = forAll (pkgs:
        let
          runtimeLibs = with pkgs; [
            libGL
            libxkbcommon
            wayland
            xorg.libX11
            xorg.libXcursor
            xorg.libXi
            xorg.libXrandr
            alsa-lib
            openssl
            # Go Live's sound: loaded when a share starts, not linked.
            libpulseaudio
          ];
        in {
          default = pkgs.rustPlatform.buildRustPackage {
            pname = "rustcord";
            version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package.version;
            src = self;

            cargoLock.lockFile = ./Cargo.lock;
            cargoBuildFlags = [ "-p" "rustcord" ];
            doCheck = false;

            # bindgenHook: libclang for BoringSSL's bindings (Discord's traffic uses Chrome's TLS).
            nativeBuildInputs = with pkgs; [ pkg-config cmake nasm rustPlatform.bindgenHook wrapGAppsHook3 ];
            buildInputs = runtimeLibs ++ (with pkgs; [
              glib
              gtk3
              webkitgtk_4_1
              libsoup_3
              glib-networking
              dbus
              xdotool
              gst_all_1.gstreamer
              gst_all_1.gst-plugins-base
              gst_all_1.gst-plugins-good
              gst_all_1.gst-plugins-bad
              # GStreamer's PipeWire source, for Go Live's screen capture.
              pipewire
            ]);

            preFixup = ''
              gappsWrapperArgs+=(--prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath runtimeLibs})
            '';

            meta.mainProgram = "rustcord";
          };
        });

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          inputsFrom = [ self.packages.${pkgs.system}.default ];
          packages = with pkgs; [ cargo rustc rust-analyzer clippy ];
          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath [
            pkgs.libGL pkgs.libxkbcommon pkgs.wayland
          ];
        };
      });
    };
}
