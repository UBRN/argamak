# Safety

Read this before you plug an adapter into a car.

**Argamak has never been tried on a real car or a real adapter.** Everything it does has been tested against its own
simulator only. The first run on your car is a test of Argamak.

Argamak is for learning how a car talks and for reading what it says. It is not a workshop tool, a diagnosis or a
proof that a car is safe to drive.

## What it refuses, and why

Argamak cannot change a car. One short list in the code ([src/car/guard.rs](../src/car/guard.rs)) decides what may be
sent: read fault codes, current values, the values kept with a fault, the results of the car's own tests, the vehicle
number and calibrations, read one identifier, and switch between the normal and the special diagnostic session, which
needs your yes ([below](#the-special-session)). Anything else is refused before a byte leaves the computer.

It can change settings of its **simulator**. Those requests are a type of their own, and only the simulator has a
function that takes them. No option, setting or argument sends one to a serial port or Bluetooth.

| Not possible | Why |
|---|---|
| Clearing fault codes | It removes the record of what went wrong, and inspection readiness results with it |
| Changing settings, coding, programming | A wrong value can switch off a function or leave a unit dead. It works on the simulator only |
| Resets, routines, actuator tests | They make the car do something |
| Security access, keys, PINs, immobiliser, mileage | A reader does not need them, and mistakes or misuse cost dearly. Only the simulated units can be unlocked, for comfort settings |
| Sending your own request or adapter command | It would go around the list |
| Reading any identifier on Volvo SPA modules | Such a read has [upset a driver assistance module](https://github.com/kylegordon/polestar4-doip) on a related car. Only a fixed list is read |
| Scanning all modules | On related cars a scan that reached the brake module has raised warnings. You name each module |
| Guessing which definitions fit a unit | The wrong file gives believable wrong values |
| Connecting on its own | A real car is used only when you name the port or the Bluetooth adapter |
| Carrying on when in doubt | After a timeout or an adapter reset nothing more is sent on that connection. Only the reset at its very start is sent once more. `report` and `full-read` go on over a new one |

An assistant connected over MCP has the same limits. It also cannot change the target, unhide identity data, or
apply a plan for the simulated car: that takes a person who types a phrase in a terminal.

## Reading is not the same as doing nothing

Every read puts a request on the car's network. `full-read` asks for much more than the other commands, but only for
what the car lists itself and for the modules you name. Use it after a first reading with the other commands went
well. A control unit with a fault or unusual firmware can react to a request that is harmless elsewhere.

**Brakes, airbag, steering and driver assistance** give their fault codes when you name one, and nothing else. In rare
cases reading alone has upset such a unit. So one command asks for its list twice at most, two seconds apart. The second
time comes only when the first brought a list, or the clear beginning of one, and never after a refusal. Argamak says so
before it connects. If the two readings differ in codes that are active or stored, it shows the codes of both and says that
the list is not known. Codes in any other state are left out, and a note counts them. Do not repeat the command to find
out: ask a workshop.

**The standard lists go to the whole car.** `dtc` without a module, `report` and `full-read` ask everybody for the stored,
the pending and the permanent codes, each two or three times. A unit of brakes, airbag, steering or driver assistance that
answers such questions is then asked as often, and Argamak cannot leave it out. Live values are a question to the whole car
too.

### The special session

A control unit is normally in its default session. Some give a part of their data only in another one, which Argamak
calls the special session (the extended diagnostic session, request `10 03`).

- **It is never opened by itself.** What a unit refuses is "not read", and where the session may help the reason names
  the option: `--special-session bsi`, for this one unit and this one command. An assistant over MCP is told to ask
  you first, each time.
- **It changes no setting.** But the unit may behave differently while it is open, so keep the car parked with the
  engine off.
- **It ends by itself.** Argamak closes it when it is done. If the connection breaks before that, the unit goes back
  about five seconds after the last request. If the unit gives no clear answer when the session is opened or closed, nothing
  more is sent on that connection, and the result says that it is not certain.
- **Never for a unit of brakes, airbag, steering or driver assistance.** The option is an error there.

If the car is not yours, ask its owner before you allow it.

## Cars where even reading is risky

Argamak speaks CAN at 500 kbit/s only, and it finds out whether your car does by sending a CAN request. It cannot
tell an older car apart before it has sent that request. It does not check the make or the year.

California's smog check programme lists these problems with scan tools
([OBD test reference, PDF](https://www.bar.ca.gov/pdf/on-board-diagnostic-test-reference.pdf)):

- **Toyota 4Runner 2003 and 2004: do not connect Argamak.** Trying to talk CAN can make the stability control lose
  its calibration and light its warning; it then needs a zero point calibration.
- **Mazda 6 2003 to 2005** (2005 with the 2.3 L engine only): connecting or disconnecting a tool with the ignition on
  or the engine running can set false fault codes and light the engine warning.
- **Ford trucks with the 7.3 L diesel, 1998 to 2003:** the engine could shut off when a tool asked for vehicle
  information (OBD service 09). Only `full-read` sends that request, and only after the car has answered on CAN. Do
  not use `full-read` on such a truck, and on any car use it with the engine off.

**BMW and MINI: do not ask a locked car.** An armed alarm can go off when the car is asked over the OBD socket
([reported for BMW i3 and others](https://github.com/Iternio-Planning-AB/abrp-obd/blob/cf63ab14e24c2248b3cfb0bd8fb637079742022c/README.md?plain=1#L30-L33),
[also for MINI](https://dauntlessdevices.com/obd-device-triggering-alarm-on-bmw-and-mini-cooper/)). Argamak cannot tell
whether the car is locked. Unlock it before you plug the adapter in.

The list is not complete. Many cars from before about 2008 do not use CAN for diagnostics. If yours is older, or you
do not know, find out before you connect.

## Before you connect

- Park the car with the parking brake on. Never run Argamak while someone drives.
- Plug the adapter in and out with the ignition off. To read, switch the ignition on and leave the engine off.
- Use a bridge cable only where the profile calls for it. A PSA cable for pins 3/8 must not go into a Volvo.
- Run one diagnostic tool at a time.
- Unplug the adapter when you are done. It can drain the battery.
- Connect only to a car that is yours or that you have permission to use.

If a warning light or anything unusual appears, switch the ignition off and unplug the adapter. If it stays, ask a
workshop, and tell them what you ran.

## Honest limits

- Module addresses and identification rules come from public projects and are unverified here.
- Single units of a BMW were never asked on a car by this project. They need an adapter that carries out `ATCEA`. Some
  copies may accept the command and not carry it out. Then a request leaves without its address byte, and no unit knows
  that it is meant.
- A value or a code can be wrong. Cheap adapters can lose or change characters, and not every damaged reply can be
  recognised. Check anything that matters with a second tool.
- Two readings of a list that agree rule out chance, not an error that comes the same way twice. How often such an error
  does harm, as far as it was measured, is in [DESIGN.md](DESIGN.md#what-this-cannot-see).
- "Seen, though not in two readings" means that a code is not certain. It can be real: some codes come and go.
  The list is then not known, whatever else is in it.
- A control unit that stays silent all the time is missing from a result, and nobody notices unless it is the engine unit.
  "No codes" is not "no faults".
- Codes are shown without their meaning. A person or an assistant who explains one can be wrong.
- A settings backup is a record of what was read. Argamak cannot restore it to a car.
- Many units cut a frame short where its message ends, and then a frame that lost characters can look whole. Such a
  value is asked for again until it is proven or comes twice in a row. The same loss twice can still give a wrong one.

## What is hidden

Hiding works by rules and can miss something. Read before you share.

| Output | What is hidden |
|---|---|
| `identify`, `zones`, MCP | the whole VIN, serial numbers, and every value that may be one or may hold a name or a text. `--show-identity` shows it for `identify` and `zones`; MCP cannot |
| `backup` | the same data is not saved. Settings are in the file |
| `report` | no fault code, no live value and no bytes of a unit are in it. In what you type yourself only a VIN is looked for; under a BMW or MINI profile also its last seven characters in `--car`, which BMW writes on their own |
| `--record` | the VIN, serial numbers, settings, and every reply with three capital letters or digits in a row. So a part number, a code or a live value can be missing too |
| the file of `full-read` | nothing: it holds the VIN, serial numbers and settings. Do not share it |
| snapshots and the journal in `~/.argamak` | nothing. Do not share them |

## If changing a real car is ever opened

That is a decision of its own, after reading has been confirmed on real cars. These are known to be missing:

- PSA units keep a record of who coded them (zone 2901). A change without it stores a fault code (B1003). Argamak does
  not write that record.
- A snapshot restores settings. It cannot repair a unit that no longer answers. Counters and history cannot be undone.
- Settings that need the same value in two units, such as the main beam assistant, cannot be changed one at a time.

## No warranty

Argamak comes under the MIT licence, **without warranty of any kind**, and you use it at your own risk. See
[LICENSE](../LICENSE).
