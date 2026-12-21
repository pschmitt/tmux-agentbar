{
  description = "A responsive tmux sidebar that knows what your coding agents are doing";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    # The zellij plugin needs a Rust with the wasm32-wasip1 standard
    # library, which the nixpkgs one lacks
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      flake-utils,
      rust-overlay,
    }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = nixpkgs.legacyPackages.${system};
        inherit ((builtins.fromTOML (builtins.readFile ./Cargo.toml)).package) version;
        wasmToolchain = (rust-overlay.lib.mkRustBin { } pkgs).stable.latest.default.override {
          targets = [ "wasm32-wasip1" ];
        };
        wasmPlatform = pkgs.makeRustPlatform {
          rustc = wasmToolchain;
          cargo = wasmToolchain;
        };
      in
      {
        packages = {
          default = pkgs.rustPlatform.buildRustPackage {
            pname = "tmux-agentbar";
            inherit version;
            src = pkgs.lib.fileset.toSource {
              root = ./.;
              fileset = pkgs.lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
                ./src
                ./plugin
                ./scripts
              ];
            };
            cargoLock.lockFile = ./Cargo.lock;

            nativeCheckInputs = [
              pkgs.tmux
              pkgs.python3
            ];
            # A real tmux server (and a stand-in for tmux-harnessd) exercises
            # init, sync, the agent states and rendering
            postCheck = ''
              bash scripts/smoke-test.sh target/${pkgs.stdenv.hostPlatform.rust.cargoShortTarget}/release/tmux-agentbar
            '';

            postInstall = ''
              install -Dm755 plugin/tmux-agentbar.tmux $out/share/tmux-plugins/tmux-agentbar/tmux-agentbar.tmux
              substituteInPlace $out/share/tmux-plugins/tmux-agentbar/tmux-agentbar.tmux \
                --replace-fail '@exe@' "$out/bin/tmux-agentbar"
              ln -s tmux-agentbar $out/bin/tmux-agb
              ln -s tmux-agentbar $out/bin/agbctl
            '';

            passthru.tmuxPlugin = "share/tmux-plugins/tmux-agentbar/tmux-agentbar.tmux";

            meta = {
              description = "A responsive tmux sidebar that knows what your coding agents are doing";
              homepage = "https://github.com/pschmitt/tmux-agentbar";
              license = pkgs.lib.licenses.gpl3Only;
              maintainers = with pkgs.lib.maintainers; [ pschmitt ];
              mainProgram = "tmux-agentbar";
              platforms = pkgs.lib.platforms.linux;
            };
          };
          tmux-agentbar = self.packages.${system}.default;

          # The zellij plugin: share/zellij/plugins/zellij-agentbar.wasm
          zellij-agentbar = wasmPlatform.buildRustPackage {
            pname = "zellij-agentbar";
            inherit ((builtins.fromTOML (builtins.readFile ./zellij/Cargo.toml)).package) version;
            src = pkgs.lib.fileset.toSource {
              root = ./zellij;
              fileset = pkgs.lib.fileset.unions [
                ./zellij/Cargo.toml
                ./zellij/Cargo.lock
                ./zellij/src
              ];
            };
            cargoLock.lockFile = ./zellij/Cargo.lock;

            buildPhase = ''
              runHook preBuild
              cargo build --release --frozen --target wasm32-wasip1
              runHook postBuild
            '';
            # The model and the drawing, natively (the plugin needs zellij)
            checkPhase = ''
              runHook preCheck
              cargo test --release --frozen --lib --target ${pkgs.stdenv.hostPlatform.rust.rustcTarget}
              runHook postCheck
            '';
            installPhase = ''
              runHook preInstall
              install -Dm644 target/wasm32-wasip1/release/zellij-agentbar.wasm \
                $out/share/zellij/plugins/zellij-agentbar.wasm
              runHook postInstall
            '';

            passthru.plugin = "share/zellij/plugins/zellij-agentbar.wasm";

            meta = {
              description = "The agentbar as a zellij plugin: tabs, their agents and a status line";
              homepage = "https://github.com/pschmitt/tmux-agentbar";
              license = pkgs.lib.licenses.gpl3Only;
              maintainers = with pkgs.lib.maintainers; [ pschmitt ];
              platforms = pkgs.lib.platforms.linux;
            };
          };
        };

        devShells.default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            rustfmt
            clippy
            tmux
            nixfmt
            statix
            deadnix
          ];
        };
        # For the zellij plugin: cd zellij && cargo build --release
        devShells.zellij = pkgs.mkShell {
          packages = [
            wasmToolchain
            pkgs.zellij
          ];
        };
      }
    )
    // {
      circus.consumerBuilds.nixos-config = {
        repository = "pschmitt/nixos-config";
        ref = "main";
        input = "tmux-agentbar";
        follows = [
          "nixpkgs"
          "flake-utils"
        ];
        packages.aarch64-linux = [
          "default"
          "zellij-agentbar"
        ];
      };

      # Linux package builds and checks run on the self-hosted nixbot.
      hydraJobs = nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (system: {
        packages = self.packages.${system} or { };
        checks = self.checks.${system} or { };
      });
    };
}
