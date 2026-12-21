{
  inputs.fenix = {
    url = "github:nix-community/fenix";
    inputs.nixpkgs.follows = "nixpkgs";
  };
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { fenix, nixpkgs, ... }:
    let
      systems = [
        "aarch64-darwin"
        "aarch64-linux"
        "x86_64-linux"
      ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
    in {
      devShells = forAllSystems (system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          rust = fenix.packages.${system}.complete.withComponents [
            "cargo"
            "clippy"
            "rust-src"
            "rustc"
            "rustfmt"
          ];
          hooks = pkgs.linkFarm "git-hooks" [
            {
              name = "pre-commit";
              path = pkgs.writeShellScript "pre-commit" ''
                set -euo pipefail
                failed=0
                for f in $(git diff --cached --name-only --diff-filter=ACM -- '*.rs'); do
                  out=$(git show ":$f" | ${rust}/bin/rustfmt --check --edition 2024)
                  if [ -n "$out" ]; then
                    echo "$out"
                    echo "unformatted: $f" >&2
                    failed=1
                  fi
                done
                exit "$failed"
              '';
            }
          ];
        in {
          default = pkgs.mkShell ({
            packages = [
              rust
              pkgs.mononoki
              fenix.packages.${system}.rust-analyzer
            ] ++ pkgs.lib.optionals pkgs.stdenv.isLinux [
              pkgs.pkg-config
              pkgs.fontconfig
            ];
            BLIT_TEST_FONT = "${pkgs.mononoki}/share/fonts/opentype/mononoki-Regular.otf";
            shellHook = ''
              git config --local core.hooksPath ${hooks} 2>/dev/null || true
            '';
          } // pkgs.lib.optionalAttrs pkgs.stdenv.isLinux {
            VK_ADD_DRIVER_FILES = "${pkgs.mesa}/share/vulkan/icd.d";
            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (with pkgs; [
              fontconfig
              libxkbcommon
              wayland
              libx11
              libxcursor
              libxi
              libxrandr
              vulkan-loader
            ]);
          });
        });
    };
}
