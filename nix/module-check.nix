{ machine, duplicate, runCommand }:

# Evaluates a host with two instances (check-instances.nix) and checks that
# their units, sockets and profile files are namespaced apart; and that a
# system account shared by two instances fails the module's assertions.

let
  cfg = machine.config;
  toplevel = cfg.system.build.toplevel;
  # Force full system evaluation without building an unrelated kernel or bootloader.
  evaluatedSystem = builtins.unsafeDiscardStringContext toplevel.drvPath;
  units = cfg.environment.etc."systemd/system".source;
  failed = builtins.filter (a: !a.assertion) duplicate.config.assertions;
in
assert cfg.users.users.alpha-agent.isSystemUser && cfg.users.users.beta-driver.createHome;
assert builtins.elem "users" cfg.users.users.alpha-agent.extraGroups;
assert cfg.environment.etc."gllmh/alpha/llm/anthropic.json".mode == "0640";
assert cfg.environment.etc."gllmh/beta/user/driver.json".group == "gllmh";
assert builtins.any (a: builtins.match ".*only one instance.*" a.message != null) failed;
runCommand "gllmh-module-eval" { inherit evaluatedSystem; } ''
  units=${units}
  for instance in alpha beta; do
    test -e "$units/multi-user.target.wants/gllmh-$instance.target"
  done
  ! test -e "$units/gllmh.target"

  alpha="$units/gllmh-alpha.target.d/10-dependencies.conf"
  grep -Fx 'Wants=gllmh-alpha-broker.service' "$alpha"
  grep -Fx 'Wants=gllmh-alpha-user-agent.socket' "$alpha"
  grep -Fx 'Wants=gllmh-alpha-valet-agent.service' "$alpha"
  grep -Fx 'Wants=gllmh-alpha-service-agent::timer.service' "$alpha"
  grep -Fx 'Upholds=gllmh-alpha-service-dispatch::draft_dispatcher.service' "$alpha"
  ! grep -q '^Requires=' "$alpha"
  ! grep -q 'beta' "$alpha"

  beta="$units/gllmh-beta.target.d/10-dependencies.conf"
  grep -Fx 'Upholds=gllmh-beta-service-driver::gate.service' "$beta"
  grep -Fx 'Wants=gllmh-beta-valet-agent.service' "$beta"

  grep -Fx 'ListenStream=/run/gllmh/beta/users/driver.sock' "$units/gllmh-beta-user-driver.socket"
  grep -Fx 'ListenStream=/run/gllmh/alpha/users/agent.sock' "$units/gllmh-alpha-user-agent.socket"
  grep -E '^ExecStart=/nix/store/[^ ]+/bin/gllmh serve --instance beta --profile loop$' "$units/gllmh-beta-broker.service"
  grep -Fx 'StateDirectory=gllmh/beta' "$units/gllmh-beta-broker.service"
  grep -E '^ExecStart=/nix/store/[^ ]+/bin/gllmh valet --instance alpha --user agent$' "$units/gllmh-alpha-valet-agent.service"
  grep -Fx 'WorkingDirectory=/var/lib/gllmh-users/alpha-agent/.gllmh' "$units/gllmh-alpha-valet-agent.service"
  grep -Fx 'BindsTo=gllmh-beta-valet-driver.service' "$units/gllmh-beta-service-driver::gate.service"
  grep -E '^ExecStart=/nix/store/[^ ]+/bin/gllmh-gate$' "$units/gllmh-beta-service-driver::gate.service"
  printf '%s\n' "$evaluatedSystem" > "$out"
''
