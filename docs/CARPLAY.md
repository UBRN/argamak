# CarPlay on a BMW or MINI head unit

**Argamak has no CarPlay.** What is here today is one check: whether anything about a head unit stands against
CarPlay on it, as far as a report from the unit can tell. It changes nothing, and it was never tried on a head unit.

## For which cars

BMW F and G series and MINI F55 to F60 with the head unit that a diagnostic tool calls `HU_ENTRYNAV2`
(`--profile bmw-fg` or `--profile mini-f`). Under any other profile the `headunit` commands stop. No other make is
offered this.

## How to use it

You need access to the unit's shell as `root`. Argamak does not get it for you, opens no connection and asks for no
password.

1. Print the text that collects the report, and read it:

        argamak --profile bmw-fg headunit collect > collect.sh

2. Run it on the unit and keep what it prints. This way no file is left on the unit:

        ssh root@UNIT sh -s < collect.sh > report.txt

3. Check the report, and name the head unit as your diagnostic tool shows it:

        argamak --profile bmw-fg headunit check report.txt --unit HU_ENTRYNAV2

The text only reads: it writes no file, lists no process, does not touch the authentication chip, opens no connection
and prints nothing of a rule file. The report has the first line of `/etc/version` as it is on the unit, so read the
report before you share it.

The check shows a value only in the form that is expected for it, such as twelve digits of date and time for the
software version or `ro` for the root file system; anything else is hidden, and it says so. A number that happens to
have the expected form is shown.

## What it says

| Result | Means | Exit status |
|---|---|---|
| `not_possible` | something that is required is not there | 0 |
| `unknown` | something that is required is not known, or the report is cut off | 3 |
| `no_obstacle_found` | nothing that was checked stands against it | 0 |

A report that cannot be used ends with status 1, a command that is written wrongly with 2. A result says
`source: file`: nothing shows that a file comes from a car.

Required: the name of the head unit, an armv7l processor with VFPv3 or VFPv4, Linux 3.2 or newer, the folder of USB
devices, `/dev/i2c-0`, and a way to a network (the USB network driver NCM or `/dev/net/tun`).

## What it does not prove

`no_obstacle_found` is not a promise. Not looked at:

- whether the authentication chip answers
- where the gear can be read, which the reversing camera depends on
- root access to the unit
- how sound can reach the speakers
- whether the software version of the unit fits

## Writing this part

No code, tables or text from CarPlay projects under the GPL or a non-commercial licence enter this repository.
Whoever writes this part works from a written description and does not read their source.
