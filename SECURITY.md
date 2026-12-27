# Security

Argamak talks to cars, so some ordinary bugs are security problems here.

## Report privately

Use **Report a vulnerability** under the repository's **Security** tab. Please do not open a public issue for:

- any way to make Argamak send a request that is not on its allowlist, or a raw command to the adapter;
- any way to open the special diagnostic session of a control unit that nobody named for it, or of brakes, airbag, steering
  or driver assistance at all;
- any way to change a car, or to reach a real port without naming it at start;
- any way to apply a plan without a person who types the phrase, or to change a zone that is on the list of what is
  never changed, even on the simulator;
- an MCP client that can switch the target or see identity data such as the VIN;
- identity data or a personal file path in output, a backup, a report, the log of attempts or an error where it should
  be hidden (snapshots and the journal in `~/.argamak` do hold it, readable by their owner only);
- a file or a reply from a car that makes Argamak read or write files it should not.

Say what you did, what happened and what you expected, with the version. A run against the simulator is the best
proof. Do not test on a car that is moving or that is not yours, and do not include a VIN or plate.

This is a small project maintained in spare time. There is no promised answer time and no bounty.

## Versions

Only the newest version gets fixes. All 0.0.x versions are experimental and have never been tried on a real car.

## Not covered

What a car, a control unit or an adapter does by itself. The known limits are in [docs/SAFETY.md](docs/SAFETY.md).
