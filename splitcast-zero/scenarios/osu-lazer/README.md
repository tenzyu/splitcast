# osu! capture launcher

The scenario owns game selection, launch and the existing Mesa policy.
The installed osu-lazer-capture, --stop and --diagnostic entry points
remain unchanged.

The Wayland proxy accepts an explicit app ID and producer command.
The launcher supplies osu! and producer.sh, which validates the isolated
Mesa reserve or explicit stock-pool opt-in before executing osu-lazer.
This moves game policy out of the generic proxy without changing the
installed launcher's selected game or graphics settings.

There is no managed-session mode in this capture release. Native ICE
session ownership remains in the integration Draft.

Run the scenario regression tests from the repository root:

~~~sh
python3 -m unittest discover -s splitcast-zero/scenarios/osu-lazer/tests -p 'test_*.py'
~~~

The [capture contract](../../domains/capture/ARCHITECTURE.md) remains in force.

## Draft managed session

The native ICE scenario invokes `osu-lazer-capture --managed` with an owned
control pipe and evidence directory. Closing that pipe disarms capture without
terminating the game. The ownership and release receipts belong to the launcher.
The ordinary desktop, `--stop` and `--diagnostic` entry points retain the
capture release behavior. Managed mode is part of the remaining integration draft.
