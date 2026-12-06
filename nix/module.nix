{ config, lib, pkgs, ... }:

# GLLMH runtimes as NixOS instances: services.gllmh.instances.<name>.
#
# Each instance is one runtime_profile with its own broker, valets, services,
# profile directory (/etc/gllmh/<name>), socket directory
# (/run/gllmh/<name>/users), broker state (/var/lib/gllmh/<name>) and units
# (gllmh-<name>.target, gllmh-<name>-broker.service, ...). See
# docs/decisions.md (instances).

let
  top = config.services.gllmh;
  json = pkgs.formats.json { };
  profileTypes = [ "runtime" "user" "llm" "composer" "tool" ];
  validInstanceName = name: builtins.match "[a-z0-9_]{1,32}" name != null;
  validProfileName = name: name != "." && name != ".." && builtins.match "[^/]+" name != null;

  expandHome = home: path:
    if path == "~" then home
    else if lib.hasPrefix "~/" path then home + "/" + lib.removePrefix "~/" path
    else path;

  # Tmpfiles paths are quoted and systemd specifiers escaped.
  tmpfilesPath = path: builtins.toJSON (lib.replaceStrings [ "%" ] [ "%%" ] path);

  instanceOptions = { name, ... }: {
    options = {
      enable = lib.mkOption {
        type = lib.types.bool;
        default = true;
        description = "Whether to run this instance. Defining an instance enables it.";
      };

      package = lib.mkOption {
        type = lib.types.package;
        default = top.package;
        defaultText = lib.literalExpression "config.services.gllmh.package";
        description = "The GLLMH package this instance runs and renders its units with.";
      };

      profile = lib.mkOption {
        type = lib.types.str;
        description = "Name of the runtime profile this instance runs.";
      };

      profiles = lib.mkOption {
        type = lib.types.either (lib.types.attrsOf (lib.types.attrsOf json.type)) lib.types.path;
        default = { };
        example = lib.literalExpression "./profiles";
        description = "Profiles as type-to-name-to-JSON attributes or a directory of JSON profiles.";
      };

      systemUsers = lib.mkOption {
        type = lib.types.attrsOf (lib.types.submodule {
          options = {
            home = lib.mkOption {
              type = lib.types.nullOr lib.types.path;
              default = null;
              description = "The system user's home. Defaults to /var/lib/gllmh-users/<name>.";
            };
            extraGroups = lib.mkOption {
              type = lib.types.listOf lib.types.str;
              default = [ ];
              description = "Additional groups for this system user.";
            };
          };
        });
        default = { };
        description = "Overrides keyed by the system_user values in this instance's user profiles.";
      };
    };
  };

  # Everything derived from one instance's options.
  mkInstance = name: icfg:
    let
      prefix = "gllmh-${name}";
      profiles =
        if builtins.isAttrs icfg.profiles then icfg.profiles
        else import ./read-profiles.nix { inherit lib; dir = icfg.profiles; };
      accountNames = lib.unique (lib.mapAttrsToList (_: profile: profile.system_user) (profiles.user or { }));

      # Use the effective NixOS home for both the installed JSON and the unit build.
      # The renderer's --dev cannot look up the final system users in the sandbox.
      userProfiles = lib.mapAttrs (_: profile:
        let home = config.users.users.${profile.system_user}.home;
        in
        profile // {
          user_data_store = expandHome home (profile.user_data_store or "~/.gllmh");
        } // lib.optionalAttrs (profile ? cwd && profile.cwd != null) {
          cwd = expandHome home profile.cwd;
        } // lib.optionalAttrs (profile ? services && profile.services != null) {
          services = lib.mapAttrs (_: service:
            service // lib.optionalAttrs (service ? cwd && service.cwd != null) {
              cwd = expandHome home service.cwd;
            }
          ) profile.services;
        }
      ) (profiles.user or { });
      resolvedProfiles = profiles // { user = userProfiles; };

      files = lib.concatLists (lib.mapAttrsToList (type: entries:
        lib.mapAttrsToList (profileName: value: {
          path = "${type}/${profileName}.json";
          text = builtins.toJSON value;
        }) entries
      ) resolvedProfiles);
      profileTree = pkgs.linkFarm "gllmh-${name}-profiles" (map (file: {
        name = file.path;
        path = pkgs.writeText (builtins.baseNameOf file.path) file.text;
      }) files);

      bin = "${icfg.package}/bin/gllmh";
      units = pkgs.runCommand "gllmh-${name}-systemd-units" { } ''
        units="$out/lib/systemd/system"
        ${bin} build --dev --instance ${lib.escapeShellArg name} --profile ${lib.escapeShellArg icfg.profile} \
          --bin ${bin} --config-dir ${profileTree} --out "$units"

        # systemd.packages installs unit files without running systemctl enable.
        # Preserve the renderer's [Install] relationships as target dependencies.
        cd "$units"
        mkdir ${prefix}.target.d
        {
          echo '[Unit]'
          for unit in *.service *.socket; do
            if [ -f "$unit" ]; then
              awk '
                /^WantedBy=${prefix}[.]target$/ { print "Wants=" FILENAME }
                /^UpheldBy=${prefix}[.]target$/ { print "Upholds=" FILENAME }
              ' "$unit"
            fi
          done
        } > ${prefix}.target.d/10-dependencies.conf
      '';
    in
    {
      inherit name icfg prefix profiles accountNames userProfiles files profileTree units;
      configDirs = [ "/etc/gllmh/${name}" ] ++ map (type: "/etc/gllmh/${name}/${type}") profileTypes;
    };

  instances = lib.mapAttrsToList mkInstance (lib.filterAttrs (_: icfg: icfg.enable) top.instances);
  allAccounts = lib.concatMap (instance: instance.accountNames) instances;

  # Account overrides from whichever instance owns the account.
  accountConfig = account:
    let owners = lib.filter (instance: builtins.hasAttr account instance.icfg.systemUsers) instances;
    in if owners == [ ] then { home = null; extraGroups = [ ]; } else (lib.head owners).icfg.systemUsers.${account};

  instanceAssertions = instance:
    let inherit (instance) name icfg profiles accountNames; in [
      {
        assertion = validInstanceName name;
        message = "services.gllmh.instances.${name}: instance names must match [a-z0-9_]{1,32}.";
      }
      {
        assertion = builtins.hasAttr icfg.profile (profiles.runtime or { });
        message = "services.gllmh.instances.${name}.profile must name a runtime in its profiles.";
      }
      {
        assertion = lib.all (type: builtins.elem type profileTypes) (builtins.attrNames profiles)
          && lib.all (entries: lib.all validProfileName (builtins.attrNames entries)) (builtins.attrValues profiles);
        message = "services.gllmh.instances.${name}.profiles must use known profile types and names that are single path components.";
      }
      {
        assertion = lib.all (account: account != "root" && account != "gllmh") accountNames;
        message = "services.gllmh.instances.${name}: participants must use accounts other than root and the gllmh broker account.";
      }
      {
        assertion = lib.all (account: builtins.elem account accountNames) (builtins.attrNames icfg.systemUsers);
        message = "services.gllmh.instances.${name}.systemUsers keys must match system_user values in its user profiles.";
      }
    ];

  removed = option: lib.mkRemovedOptionModule [ "services" "gllmh" option ]
    "GLLMH runtimes are configured per instance: set services.gllmh.instances.<name>.${option} instead.";
in
{
  imports = map removed [ "enable" "profile" "profiles" "systemUsers" ];

  options.services.gllmh = {
    package = lib.mkOption {
      type = lib.types.package;
      default = pkgs.pkgsStatic.callPackage ./package.nix { };
      defaultText = lib.literalMD "The bundled static GLLMH package.";
      description = "The default GLLMH package for every instance.";
    };

    instances = lib.mkOption {
      type = lib.types.attrsOf (lib.types.submodule instanceOptions);
      default = { };
      example = lib.literalExpression ''
        {
          work = {
            profile = "workflow";
            profiles = ./profiles;
            systemUsers.scout.home = "/var/lib/scout";
          };
        }
      '';
      description = ''
        GLLMH runtimes, one per attribute. Each runs one runtime_profile with its
        own units (gllmh-<name>.target, ...), profile directory /etc/gllmh/<name>,
        sockets under /run/gllmh/<name> and broker state under /var/lib/gllmh/<name>.
        A system account may belong to only one instance.
      '';
    };
  };

  config = lib.mkIf (instances != [ ]) {
    assertions = lib.concatMap instanceAssertions instances ++ [
      {
        assertion = lib.length allAccounts == lib.length (lib.unique allAccounts);
        message = "services.gllmh.instances: a system account may belong to only one instance (its store and local.sock are per account).";
      }
    ];

    users.groups = lib.genAttrs ([ "gllmh" ] ++ allAccounts) (_: { });
    users.users = lib.genAttrs allAccounts (account:
      let overrides = accountConfig account;
      in {
        isSystemUser = true;
        group = lib.mkDefault account;
        home = lib.mkDefault (if overrides.home == null then "/var/lib/gllmh-users/${account}" else overrides.home);
        createHome = true;
        inherit (overrides) extraGroups;
      }
    ) // {
      gllmh = {
        isSystemUser = true;
        group = "gllmh";
      };
    };

    environment.systemPackages = lib.unique (map (instance: instance.icfg.package) instances);

    environment.etc = builtins.listToAttrs (lib.concatMap (instance:
      map (file: lib.nameValuePair "gllmh/${instance.name}/${file.path}" {
        source = "${instance.profileTree}/${file.path}";
        mode = "0640";
        user = "root";
        group = "gllmh";
      }) instance.files
    ) instances);

    systemd.tmpfiles.rules =
      [ "d /etc/gllmh 0750 root gllmh -" ]
      ++ lib.concatMap (instance:
        map (dir: "d ${dir} 0750 root gllmh -") instance.configDirs
        # The valet's WorkingDirectory defaults to its store, which must exist before ExecStart.
        ++ lib.mapAttrsToList (_: user:
          let account = config.users.users.${user.system_user};
          in "d ${tmpfilesPath user.user_data_store} 0700 ${account.name} ${account.group} -"
        ) instance.userProfiles
      ) instances;

    systemd.packages = map (instance: instance.units) instances;
    systemd.targets = builtins.listToAttrs (map (instance:
      lib.nameValuePair instance.prefix { wantedBy = [ "multi-user.target" ]; }
    ) instances);
  };
}
