{
  inputs = {
    # Needed due to vendoring datastar
    self.submodules = true;

    nixpkgs.url = "nixpkgs/nixos-unstable";

    pre-commit-hooks.url = "github:cachix/git-hooks.nix";
    pre-commit-hooks.inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs =
    inputs:
    let
      forEachSupportedSystem =
        let
          supportedSystems = [
            "x86_64-linux"
            "aarch64-darwin"
          ];
        in
        f:
        inputs.nixpkgs.lib.genAttrs supportedSystems (
          system:
          let
            overlays = [ ];
            pkgs = import inputs.nixpkgs {
              inherit overlays system;
              config.allowUnfreePredicate = pkg: inputs.nixpkgs.lib.getName pkg == "google-chrome";
            };
            pre-commit-hooks = inputs.pre-commit-hooks.lib.${system}.run;
            # Chromium's renderer crashes on a page with a text field when there are no fonts, so
            # it doesn't rely on the host's. nixpkgs has no Chromium for macOS, which always has
            # fonts; its Chrome is the same version as its ChromeDriver.
            test-browser =
              if pkgs.stdenv.hostPlatform.isDarwin then
                pkgs.lib.getExe pkgs.google-chrome
              else
                pkgs.writeShellScript "test-browser" ''
                  export FONTCONFIG_FILE=${pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts.minimal ]; }}
                  exec ${pkgs.lib.getExe pkgs.chromium} "$@"
                '';
          in
          f {
            inherit pkgs pre-commit-hooks test-browser;
            inherit (inputs.self.checks.${system}) pre-commit-check;
          }
        );
    in
    {
      devShells = forEachSupportedSystem (
        {
          pkgs,
          pre-commit-check,
          test-browser,
          ...
        }:
        let
          cargo-cheers-dev = pkgs.writeShellApplication {
            name = "cargo-cheers";
            runtimeInputs = with pkgs; [
              cargo
              rustc
            ];
            text = ''
              exec cargo run --quiet --package cargo-cheers -- "$@"
            '';
          };
        in
        {
          default = pkgs.mkShell {
            env = {
              CHROME_BIN = "${test-browser}";
              LD_LIBRARY_PATH = "${pkgs.lib.makeLibraryPath [ pkgs.openssl ]}";
            };

            packages =
              with pkgs;
              [
                openssl
                pkg-config

                act
                chromedriver
                util-linux

                cargo
                rustc
                cargo-deny
                cargo-machete
                cargo-nextest
                rust-analyzer
                dioxus-cli

                cargo-cheers-dev
              ]
              ++ lib.optional stdenv.hostPlatform.isLinux chromium;

            inherit (pre-commit-check) shellHook;
            buildInputs = pre-commit-check.enabledPackages;
          };
        }
      );

      checks = forEachSupportedSystem (
        {
          pkgs,
          pre-commit-hooks,
          test-browser,
          ...
        }:
        let
          cargo-cheers-dev = pkgs.writeShellApplication {
            name = "cargo-cheers";
            runtimeInputs = with pkgs; [
              cargo
              rustc
            ];
            text = ''
              exec cargo run --quiet --package cargo-cheers -- "$@"
            '';
          };
          readme-sync-check = pkgs.writeShellApplication {
            name = "readme-sync-check";
            runtimeInputs = [ pkgs.python3 ];
            text = ''
              python3 ${./scripts/readme-sync-check.py}
            '';
          };
          readme-doctest-check = pkgs.writeShellApplication {
            name = "readme-doctest-check";
            runtimeInputs = [ rust-hook-env ];
            text = ''
              rust-hook-env cargo test --doc -p cheers --all-features
            '';
          };
          rust-hook-env = pkgs.writeShellApplication {
            name = "rust-hook-env";
            runtimeInputs = with pkgs; [
              bash
              cargo
              cargo-nextest
              chromedriver
              clippy
              cmake
              coreutils
              openssl
              pkg-config
              rustc
              stdenv.cc
              util-linux
            ];
            text = ''
              export CHROME_BIN=${test-browser}
              ${pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isDarwin ''
                export LIBRARY_PATH=${pkgs.lib.getLib pkgs.libiconv}/lib
              ''}
              exec "$@"
            '';
          };
          nextest-no-debug-assertions = pkgs.writeShellApplication {
            name = "nextest-no-debug-assertions";
            runtimeInputs = [ rust-hook-env ];
            # Dependencies keep their debug assertions so that the build from `nextest` is reused.
            text = ''
              rust-hook-env cargo nextest run --workspace \
                --config 'profile.dev.debug-assertions=false' \
                --config 'profile.dev.package."*".debug-assertions=true'
            '';
          };
          nix-package-build-check = pkgs.writeShellApplication {
            name = "nix-package-build-check";
            runtimeInputs = [ pkgs.nix ];
            text = ''
              if [ -n "''${NIX_BUILD_TOP:-}" ]; then
                echo "Skipping nix package build inside a Nix build."
                exit 0
              fi

              nix build \
                --extra-experimental-features 'nix-command flakes' \
                --print-build-logs \
                --no-link \
                ".#packages.${pkgs.stdenv.hostPlatform.system}.default"
            '';
          };
          skill-rust-block-fmt = pkgs.writeShellApplication {
            name = "skill-rust-block-fmt";
            runtimeInputs = [
              cargo-cheers-dev
              pkgs.python3
              pkgs.rustfmt
            ];
            text = ''
              python3 ${./scripts/format-skill-rust-blocks.py} "$@"
            '';
          };
        in
        {
          default-package-build = inputs.self.packages.${pkgs.stdenv.hostPlatform.system}.default;

          pre-commit-check =
            let
              default_stages = [
                "pre-push"
                "manual"
              ];
            in
            pre-commit-hooks {
              src = ./.;
              package = pkgs.prek;
              inherit default_stages;
              excludes = [
                "(^|/)\\.direnv/"
              ];
              hooks = {
                rustfmt = {
                  enable = true;
                  raw.priority = 0;
                };
                skill-rust-block-fmt = {
                  enable = true;
                  name = "format Rust blocks in skill files";
                  entry = "${skill-rust-block-fmt}/bin/skill-rust-block-fmt";
                  files = "^skills/.*\\.md$";
                  raw.priority = 0;
                };
                nixfmt = {
                  enable = true;
                  raw.priority = 0;
                };
                nix-package-build = {
                  enable = true;
                  name = "nix package build";
                  entry = "${nix-package-build-check}/bin/nix-package-build-check";
                  pass_filenames = false;
                  always_run = true;
                  stages = [
                    "pre-push"
                    "manual"
                  ];
                  raw.priority = 0;
                };
                shellcheck = {
                  enable = true;
                  raw.priority = 0;
                  excludes = [ "(^|/)\\.envrc$" ];
                };
                commitlint =
                  let
                    config = pkgs.writeText "commitlint.config.json" (
                      builtins.toJSON { extends = [ "@commitlint/config-conventional" ]; }
                    );
                  in
                  {
                    enable = true;
                    name = "commitlint";
                    entry = "${pkgs.commitlint}/bin/commitlint --from origin/main --to HEAD --config ${config}";
                    raw.priority = 0;
                    pass_filenames = false;
                    always_run = true;
                  };
                readme-sync = {
                  enable = true;
                  raw.priority = 30;
                  name = "README example sync";
                  entry = "${readme-sync-check}/bin/readme-sync-check";
                  pass_filenames = false;
                  always_run = true;
                };
                cargo-machete = {
                  enable = true;
                  raw.priority = 30;
                  name = "cargo-machete";
                  entry = ''
                    sh -eu -c '${rust-hook-env}/bin/rust-hook-env cargo metadata --no-deps --format-version 1 \
                      | ${pkgs.jq}/bin/jq -r ".packages[] | select(.name != \"workspace-hack\") | .manifest_path" \
                      | while IFS= read -r manifest; do
                          ${pkgs.cargo-machete}/bin/cargo-machete --with-metadata --fix "$manifest";
                        done'
                  '';
                  always_run = true;
                  pass_filenames = false;
                };
                taplo = {
                  enable = true;
                  raw.priority = 30;
                };
                typos = {
                  enable = true;
                  raw.priority = 30;
                  stages = default_stages ++ [ "commit-msg" ];
                };
                actionlint = {
                  enable = true;
                  raw.priority = 30;
                };
                check-added-large-files = {
                  enable = true;
                  raw.priority = 30;
                };
                check-case-conflicts = {
                  enable = true;
                  raw.priority = 30;
                  stages = [
                    "pre-commit"
                    "pre-push"
                    "manual"
                  ];
                };
                check-merge-conflicts = {
                  enable = true;
                  raw.priority = 30;
                  stages = [
                    "pre-commit"
                    "pre-push"
                    "manual"
                  ];
                };
                cargo-deny = {
                  enable = true;
                  raw.priority = 30;
                  name = "cargo-deny";
                  entry = "${pkgs.cargo-deny}/bin/cargo-deny check";
                  files = "(^|/)(Cargo\\.toml|Cargo\\.lock|deny\\.toml)$";
                  pass_filenames = false;
                };
                deadnix = {
                  enable = true;
                  raw.priority = 30;
                };
                gitleaks = {
                  enable = true;
                  raw.priority = 30;
                  name = "gitleaks";
                  package = pkgs.gitleaks;
                  entry = "${pkgs.gitleaks}/bin/gitleaks git --staged --no-banner --verbose";
                  always_run = true;
                  pass_filenames = false;
                  stages = [
                    "pre-commit"
                    "manual"
                  ];
                };
                statix = {
                  enable = true;
                  raw.priority = 30;
                  settings.ignore = [
                    ".direnv/**"
                  ];
                };
                biome = {
                  enable = true;
                  excludes = [
                    "(^|/)vendor/"
                    "^crates/cheers/src/router/assets/runtime/"
                    "^crates/cheers/tests/ui/"
                  ];
                  raw.types_or = [
                    "ts"
                    "json"
                    "css"
                  ];
                  raw.priority = 30;
                  settings.write = true;
                };
                clippy-workspace = {
                  enable = true;
                  name = "clippy";
                  entry = "${rust-hook-env}/bin/rust-hook-env cargo clippy --offline --all-features --all-targets --keep-going -- -D warnings";
                  files = "\\.rs$";
                  pass_filenames = false;
                  raw.priority = 40;
                };
                nextest = {
                  enable = true;
                  raw.priority = 41;
                  raw.groups = [ "test" ];
                  name = "nextest";
                  entry = "${rust-hook-env}/bin/rust-hook-env cargo nextest run --workspace";
                  pass_filenames = false;
                };
                nextest-all-features = {
                  enable = true;
                  raw.priority = 42;
                  raw.groups = [ "test-all-features" ];
                  name = "nextest (--all-features)";
                  entry = "${rust-hook-env}/bin/rust-hook-env cargo nextest run -p cheers -p cheers-ast -p cheers-macros --all-features";
                  pass_filenames = false;
                };
                readme-doctests = {
                  enable = true;
                  raw.priority = 41;
                  raw.groups = [ "test-all-features" ];
                  name = "README doctests";
                  entry = "${readme-doctest-check}/bin/readme-doctest-check";
                  pass_filenames = false;
                  always_run = true;
                };
                nextest-no-debug-assertions = {
                  enable = true;
                  raw.priority = 44;
                  raw.groups = [ "test" ];
                  name = "nextest (no debug assertions)";
                  entry = "${nextest-no-debug-assertions}/bin/nextest-no-debug-assertions";
                  pass_filenames = false;
                };
              };
              settings = {
                rust.check.cargoDeps = pkgs.rustPlatform.importCargoLock {
                  lockFile = ./Cargo.lock;
                };
              };
            };
        }
      );

      packages = forEachSupportedSystem (
        { pkgs, ... }:
        {
          default = pkgs.rustPlatform.buildRustPackage {
            name = "cargo-cheers";
            src = ./.;
            cargoBuildFlags = [ "-p=cargo-cheers" ];

            cargoLock = {
              lockFile = ./Cargo.lock;
            };

            doCheck = false;
          };
        }
      );
    };
}
