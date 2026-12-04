# osu! capture launcher

The scenario owns the desktop launcher and the existing osu! capture policy.
The stable osu-lazer-capture, --stop and --diagnostic entry points remain
unchanged. Version 0.1.3 retains the original two-argument proxy invocation.

Run the launcher regression tests from the repository root:

~~~sh
python3 -m unittest discover -s splitcast-zero/scenarios/osu-lazer/tests -p 'test_*.py'
~~~

The [capture contract](../../domains/capture/ARCHITECTURE.md) remains in force.
