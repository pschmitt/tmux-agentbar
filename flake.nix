{
  description = "A responsive tmux sidebar that knows what your coding agents are doing";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs =
    {
      self,
      nixpkgs,
      flake-utils,
    }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = nixpkgs.legacyPackages.${system};
        inherit ((builtins.fromTOML (builtins.readFile ./Cargo.toml)).package) version;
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

            nativeCheckInputs = [ pkgs.tmux ];
            # A real tmux server exercises init, sync, hooks and rendering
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
        ];
      };

      # Linux package builds and checks run on the self-hosted nixbot.
      hydraJobs = nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (system: {
        packages = self.packages.${system} or { };
        checks = self.checks.${system} or { };
      });
    };
}
