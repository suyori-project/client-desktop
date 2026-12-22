{
  description = "Suyori Desktop for Linux Wayland";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/f13cc2263db2091fb4650f8029eb334455cbde33";

  outputs =
    { self, nixpkgs }:
    let
      forLinux = nixpkgs.lib.genAttrs [ "x86_64-linux" ];
    in
    {
      packages = forLinux (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          inherit (pkgs) lib;
          workspaceSrc = lib.fileset.toSource {
            root = ./.;
            fileset = lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./crates
              ./src
              ./tests
              ./licenses
              ./packaging/suyori-desktop.desktop
              ./packaging/suyori-desktop.svg
              ./LICENSE
              ./THIRD_PARTY_NOTICES.md
            ];
          };
          cargoLock = {
            lockFile = ./Cargo.lock;
            outputHashes = {
              "suyori-client-core-0.1.0" = "sha256-3M7/gu1naIqVLkV7Eyko69qJOaRhnqGwpJweIdDBpoE=";
              "suyori-contracts-0.1.0" = "sha256-6MNwmmsVy1nvMdMHTeZkfR44mhlSYH4pIpw8V4/8G7o=";
            };
          };
          runtime = pkgs.writeText "nix-runtime.json" (
            builtins.toJSON {
              inherit (nixpkgs) rev;
              mpv = { inherit (pkgs.mpv-unwrapped) version mesonFlags; };
              ffmpeg = { inherit (pkgs.ffmpeg) version configureFlags; };
              libass = { inherit (pkgs.libass) version configureFlags; };
            }
          );
          gpuiBuildInputs = [
            pkgs.fontconfig
            pkgs.freetype
            pkgs.libxkbcommon
            pkgs.wayland
            pkgs.libxcb
            pkgs.vulkan-loader
            pkgs.libglvnd
          ];
          gpuiRuntimePath = lib.makeLibraryPath [
            pkgs.mpv-unwrapped
            pkgs.wayland
            pkgs.libxkbcommon
            pkgs.vulkan-loader
            pkgs.libglvnd
            pkgs.fontconfig
            pkgs.freetype
            pkgs.libxcb
          ];
        in
        {
          default = pkgs.rustPlatform.buildRustPackage {
            pname = "suyori-desktop";
            version = (lib.importTOML ./Cargo.toml).package.version;
            src = workspaceSrc;
            inherit cargoLock;
            cargoBuildFlags = [ "-p" "suyori-desktop" ];
            cargoTestFlags = [ "-p" "suyori-desktop" ];
            nativeBuildInputs = [
              pkgs.makeWrapper
              pkgs.pkg-config
            ];
            buildInputs = [ pkgs.aws-lc ];
            postInstall = ''
              mkdir -p "$out/share/doc/suyori-desktop"
              cp -r licenses LICENSE THIRD_PARTY_NOTICES.md "$out/share/doc/suyori-desktop/"
              cp ${runtime} "$out/share/doc/suyori-desktop/nix-runtime.json"
              install -Dm644 packaging/suyori-desktop.desktop "$out/share/applications/suyori-desktop.desktop"
              install -Dm644 packaging/suyori-desktop.svg "$out/share/icons/hicolor/scalable/apps/suyori-desktop.svg"
              wrapProgram "$out/bin/suyori-desktop" \
                --prefix LD_LIBRARY_PATH : ${
                  lib.makeLibraryPath [
                    pkgs.mpv-unwrapped
                    pkgs.wayland
                    pkgs.libxkbcommon
                    pkgs.libglvnd
                  ]
                }
            '';
            meta = {
              mainProgram = "suyori-desktop";
              license = lib.licenses.gpl3Plus;
              platforms = [ system ];
            };
          };

          gpui-prototype = pkgs.rustPlatform.buildRustPackage {
            pname = "suyori-gpui-prototype";
            version = (lib.importTOML ./crates/gpui-prototype/Cargo.toml).package.version;
            src = workspaceSrc;
            inherit cargoLock;
            cargoBuildFlags = [ "-p" "suyori-gpui-prototype" ];
            cargoTestFlags = [ "-p" "suyori-gpui-prototype" ];
            nativeBuildInputs = [
              pkgs.makeWrapper
              pkgs.pkg-config
            ];
            buildInputs = gpuiBuildInputs;
            postInstall = ''
              wrapProgram "$out/bin/suyori-gpui-prototype" \
                --prefix LD_LIBRARY_PATH : ${gpuiRuntimePath}
            '';
            meta = {
              mainProgram = "suyori-gpui-prototype";
              license = lib.licenses.gpl3Plus;
              platforms = [ system ];
            };
          };
        }
      );

      devShells = forLinux (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          inherit (pkgs) lib;
          runtimeLibs = [
            pkgs.mpv-unwrapped
            pkgs.wayland
            pkgs.libxkbcommon
            pkgs.vulkan-loader
            pkgs.libglvnd
            pkgs.fontconfig
            pkgs.freetype
            pkgs.libxcb
          ];
        in
        {
          default = pkgs.mkShell {
            nativeBuildInputs = [
              pkgs.pkg-config
              pkgs.rustc
              pkgs.cargo
              pkgs.rustfmt
              pkgs.clippy
              pkgs.cargo-deny
              pkgs.weston
              pkgs.ffmpeg
              pkgs.jq
            ];
            buildInputs = [
              pkgs.aws-lc
              pkgs.fontconfig
              pkgs.freetype
              pkgs.libxkbcommon
              pkgs.wayland
              pkgs.libxcb
              pkgs.vulkan-loader
              pkgs.libglvnd
              pkgs.mpv-unwrapped
            ];
            LD_LIBRARY_PATH = lib.makeLibraryPath runtimeLibs;
          };
        }
      );

      checks = forLinux (system: {
        desktop = self.packages.${system}.default;
        gpui-prototype = self.packages.${system}.gpui-prototype;
      });
    };
}
