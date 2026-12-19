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
          runtime = pkgs.writeText "nix-runtime.json" (
            builtins.toJSON {
              inherit (nixpkgs) rev;
              mpv = { inherit (pkgs.mpv-unwrapped) version mesonFlags; };
              ffmpeg = { inherit (pkgs.ffmpeg) version configureFlags; };
              libass = { inherit (pkgs.libass) version configureFlags; };
            }
          );
        in
        {
          default = pkgs.rustPlatform.buildRustPackage {
            pname = "suyori-desktop";
            version = (lib.importTOML ./Cargo.toml).package.version;
            src = lib.fileset.toSource {
              root = ./.;
              fileset = lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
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
                "suyori-client-core-0.1.0" = "sha256-IHMvaFihPU2Bof5fwRB3ubEbtM04fcSHEHIsDydiLBA=";
                "suyori-contracts-0.1.0" = "sha256-OT/jCM3aaL8izoeB6p1Ezu572ZVLOj6xyOstszXIAec=";
              };
            };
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
        }
      );
      checks = forLinux (system: {
        desktop = self.packages.${system}.default;
      });
    };
}
