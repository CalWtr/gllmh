# GLLMH on NixOS 26.05

The flake packages GLLMH and the example services (`acceptance-services`:
`gllmh-timer`, `gllmh-draft-dispatcher`, `gllmh-gate`) for `x86_64-linux`. It
pins the NixOS 26.05 channel in `flake.lock`. Nix uses the machine's configured
proxy and substituters, including PC-1's USTC mirror.

## Instances

`nixosModules.gllmh` (also `nixosModules.default`) runs GLLMH runtimes as
instances. Each attribute of `services.gllmh.instances` is one runtime_profile
with its own broker, valets and services, kept apart from every other instance.

| Thing | Instance `<i>` |
| --- | --- |
| units | `gllmh-<i>.target`, `gllmh-<i>-broker.service`, `gllmh-<i>-user-<user>.socket`, `gllmh-<i>-valet-<user>.service`, `gllmh-<i>-service-<owner>::<service>.service` |
| profiles | `/etc/gllmh/<i>/<type>/<name>.json` |
| broker sockets | `/run/gllmh/<i>/users/<user>.sock` |
| broker log | `/var/lib/gllmh/<i>/broker.db`, unless the runtime sets `broker_db_path` |

Instance names match `[a-z0-9_]{1,32}`. A system account may belong to only one
instance, because its store and `local.sock` are per account. The module checks
both.

## Configure an instance

Add the flake as an input of the host flake and import its module.

```nix
inputs.gllmh.url = "github:CalWtr/gllmh";
# in the nixosSystem modules list:
inputs.gllmh.nixosModules.gllmh
```

Then define instances in a host module.

```nix
services.gllmh.instances.work = {
  profile = "workflow";
  profiles = ./profiles;              # or profiles.<type>.<name> = { ... };
  systemUsers.scout.home = "/var/lib/scout";
};
```

The directory holds files such as `profiles/runtime/workflow.json` and
`profiles/user/scout.json`. The module declares an account for each
`system_user`, with a matching primary group and a home under
`/var/lib/gllmh-users/<account>` unless `systemUsers.<account>.home` says
otherwise. `systemUsers.<account>.extraGroups` grants more groups. Each
instance's `package` defaults to `services.gllmh.package`, the bundled static
build. `enable = false` keeps an instance defined but stopped and uninstalled.

Use a dedicated private directory for each `user_data_store`. The module
creates the store at mode `0700` so systemd can enter it before the valet
starts. It expands `~` in each user's store and working directory paths using
that account's configured home. Create any explicit working directories
separately and give their system users access. Use Nix store paths for
executables in profiles.

NixOS installs the profiles as `root:gllmh`, with `0750` directories and `0640`
files. The build-time profile JSON also lives in the readable Nix store, so keep
secret values out of profiles. Provider keys belong in agent-owned `0400` files
outside the store. One way is a tmpfiles copy from a private source:

```nix
systemd.tmpfiles.rules = [
  "C /etc/gllmh-keys/openai-scout - - - - /path/outside/the/store"
  "z /etc/gllmh-keys/openai-scout 0400 scout scout -"
];
```

`C` copies only when the target is missing; delete it to pick up a new key.

## Operate an instance

```sh
gllmh check --instance work --profile workflow     # as root: checks accounts and key modes
systemctl status gllmh-work.target gllmh-work-broker.service
journalctl -u gllmh-work-broker.service -u 'gllmh-work-valet-*' -u 'gllmh-work-service-*'
systemctl restart gllmh-work.target
```

Change profiles in the host configuration and build a new generation, so the
generated units and installed profiles come from the same source. After
activating a changed profile, restart the instance's target so the broker and
valets load it. Attach as a participant with
`sudo -u <account> -H gllmh attach`.

## Migrating from the flat options

`services.gllmh.{enable,profile,profiles,systemUsers}` are removed; evaluation
names the replacement. Moving a runtime into an instance renames its units and
moves its broker sockets, profile directory and default broker log; stores in
the participants' homes stay where they are. Set `broker_db_path` in the
runtime profile to keep using an existing broker log.
