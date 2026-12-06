{
  description = "GLLMH, a Linux system-user harness for humans, agents and services";

  inputs.nixpkgs.url = "tarball+https://channels.nixos.org/nixos-26.05/nixexprs.tar.zst";

  outputs = { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      host = extra: nixpkgs.lib.nixosSystem {
        inherit system;
        modules = [
          self.nixosModules.gllmh
          ./nix/check-instances.nix
          {
            system.stateVersion = "26.05";
            boot.loader.grub.devices = [ "nodev" ];
            fileSystems."/" = {
              device = "/dev/disk/by-label/nixos";
              fsType = "ext4";
            };
          }
          extra
        ];
      };
    in
    {
      packages.${system} = {
        default = pkgs.pkgsStatic.callPackage ./nix/package.nix { };
        acceptance-services = pkgs.pkgsStatic.callPackage ./nix/package.nix { kind = "acceptance-services"; };
      };

      nixosModules = {
        default = self.nixosModules.gllmh;
        gllmh = import ./nix/module.nix;
      };

      checks.${system} = {
        cargo-test = pkgs.callPackage ./nix/package.nix { kind = "tests"; };
        module-eval = pkgs.callPackage ./nix/module-check.nix {
          machine = host { };
          # beta's agent account reused by alpha: must fail the assertions.
          duplicate = host { services.gllmh.instances.alpha.profiles.user.agent.system_user = nixpkgs.lib.mkForce "beta-agent"; };
        };
      };

      devShells.${system}.default = pkgs.mkShell {
        packages = with pkgs; [ cargo rustc clippy rustfmt sqlite ];
      };
    };
}
