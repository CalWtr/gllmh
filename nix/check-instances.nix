{ lib, pkgs, ... }:

# Two GLLMH instances on one host, for the module-eval check: `alpha` runs the
# section-9 acceptance profiles, `beta` a gate in front of one agent.

let
  fixtures = import ./read-profiles.nix { inherit lib; dir = ../tests/fixtures/acceptance; };
  services = pkgs.pkgsStatic.callPackage ./package.nix { kind = "acceptance-services"; };
in
{
  services.gllmh.instances.alpha = {
    profile = "acceptance";
    profiles = lib.recursiveUpdate fixtures {
      user.user.system_user = "alpha-user";
      user.agent.system_user = "alpha-agent";
      user.worker_agent.system_user = "alpha-worker";
      user.dispatch.system_user = "alpha-dispatch";
      user.agent.services.timer.command = "${services}/bin/gllmh-timer";
      user.dispatch.services.draft_dispatcher.command = "${services}/bin/gllmh-draft-dispatcher";
    };
    systemUsers.alpha-agent.extraGroups = [ "users" ];
  };

  services.gllmh.instances.beta = {
    profile = "loop";
    profiles = {
      runtime.loop = {
        name = "loop";
        users = [ "driver" "agent" ];
        allow_messages = { };
        allow_directives."driver::gate" = [ "agent" ];
        restart = "on_failure";
      };
      user.driver = {
        name = "driver";
        system_user = "beta-driver";
        services.gate = {
          command = "${services}/bin/gllmh-gate";
          args = [ ];
          restart = "on_failure";
          required = true;
          config = { to = "agent"; ask_socket = "/var/lib/gllmh-users/beta-driver/ask.sock"; };
        };
      };
      user.agent = {
        name = "agent";
        system_user = "beta-agent";
        composer_profile = "directive";
        llm_profiles = [ "anthropic" ];
      };
      composer.directive = fixtures.composer.directive;
      llm.anthropic = fixtures.llm.anthropic;
    };
  };
}
