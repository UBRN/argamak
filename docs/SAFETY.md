# Safety

Read this before you plug an adapter into a car.

**Argamak has never been tried on a real car or a real adapter.** Everything it does has been tested against its own
simulator only. The first run on your car is a test of Argamak.

Argamak is for learning how a car talks and for reading what it says. It is not a workshop tool, a diagnosis or a
proof that a car is safe to drive.

## What it refuses, and why

Argamak cannot change a car. One short list in the code ([src/car/guard.rs](../src/car/guard.rs)) decides what may be
sent: read fault codes, current values, the values kept with a fault, the results of the car's own tests, the vehicle
number and calibrations, read one identifier, and switch between the normal and the extended diagnostic session.
Anything else is refused before a byte leaves the computer.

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
| Scanning all modules | On related cars a scan that reached the brake module has raised warnings. You name one module |
| Guessing which definitions fit a unit | The wrong file gives believable wrong values |
| Connecting on its own | A real car is used only when you name the port or the Bluetooth adapter |
| Carrying on when in doubt | After a timeout or an adapter reset nothing more is sent on that connection |

An assistant connected over MCP has the same limits. It also cannot change the target, unhide identity data, or
apply a plan for the simulated car: that takes a person who types a phrase in a terminal.

## Reading is not the same as doing nothing

Every read puts a request on the car's network. To read a module, Argamak may open an extended diagnostic session.
It never does that on the brakes, the airbag or the steering: if one of them refuses, the refusal is the result.
`full-read` asks for much more than the other commands, but only for what the car lists itself and for the modules you
name. Use it after a first reading with the other commands went well. A
control unit with a fault or unusual firmware can react to a request that is harmless elsewhere.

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
- A value or a code can be wrong. Cheap adapters can lose or change characters, and not every damaged reply can be
  recognised. Read twice, and check anything that matters with a second tool.
- A control unit that stays silent may be missing from a result. "No codes" is not "no faults".
- Codes are shown without their meaning. A person or an assistant who explains one can be wrong.
- Hiding of the VIN and other identity data works by rules and can miss something. Read before you share.
- The file of `full-read` hides nothing: it holds the VIN, serial numbers and settings. Do not share it. `report` and
  `--record` are for that.
- A settings backup is a record of what was read. Argamak cannot restore it to a car.
- A frame that lost a character is refused where the standard asks for full frames. Units outside standard OBD may cut
  their frames short, and there a lost character can give a wrong value.

## If changing a real car is ever opened

That is a decision of its own, after reading has been confirmed on real cars. These are known to be missing:

- PSA units keep a record of who coded them (zone 2901). A change without it stores a fault code (B1003). Argamak does
  not write that record.
- A snapshot restores settings. It cannot repair a unit that no longer answers. Counters and history cannot be undone.
- Settings that need the same value in two units, such as the main beam assistant, cannot be changed one at a time.

## No warranty

Argamak comes under the MIT licence, **without warranty of any kind**, and you use it at your own risk. See
[LICENSE](../LICENSE).
