# First reading with a Vgate iCar Pro 2S

One page, in order: first a short standard reading, then a full one. It takes about twenty minutes, only reads, and has
never been done before: this is the first time Argamak meets a real adapter and a real car. If a step does not end as
it says here, stop there. What you have by then is already useful.

It is written for macOS and a petrol car from 2008 or newer with standard OBD-II over CAN, such as an Opel Corsa F.
Read [SAFETY.md](SAFETY.md) first: a few cars must not be connected at all.

## Before you go to the car

1. Build the program: `cargo build --release`. Run the commands below in this folder.
2. Allow Bluetooth for the terminal: System Settings, Privacy & Security, Bluetooth.
3. Close every other car app, also on your phone. The adapter takes one connection at a time.
4. Run `./target/release/argamak ports --scan` once at home. macOS asks for the Bluetooth permission now and not at the
   car, and the number of other devices shows that Bluetooth works.
5. Make a folder for the files of today:

        mkdir -p ~/first-read

Every command ends by itself, after half a minute at most for one question. Wait for it: Ctrl-C loses the last answer,
and in the full reading the part that is being read.

## At the car: the standard reading

Park on level ground with the parking brake on. Then:

1. **Ignition off.** Plug the adapter into the OBD socket.
2. **Ignition on, engine off.** The dashboard has to be lit. With a start button, press it without the brake or clutch.
   With the ignition off the car stays silent and every answer below is an error such as `NO DATA`,
   `CAN ERROR` or `UNABLE TO CONNECT`.
3. Look for the adapter. Nothing is connected yet:

        ./target/release/argamak ports --scan

   **Good:** a line `ble: IOS-Vlink`. If yours has another name, use that one below.
   **Stop** if there is none. The text says whether Bluetooth itself works.
4. Ask the adapter and the car how they are:

        ./target/release/argamak --ble IOS-Vlink --record ~/first-read/1-status.txt status

   **Good:** `source: vehicle`, a voltage of about 12 V, and `car: answers`. macOS may ask to pair the adapter: accept.
   **Stop** if the source is `simulator`, or if there is an error.
5. Read the fault codes:

        ./target/release/argamak --ble IOS-Vlink --record ~/first-read/2-dtc.txt dtc

   **Good:** a list or `no codes` for `stored` and `pending`. An `ERROR` for `permanent` alone is normal: many cars do
   not give that list, and the text says so.
6. Read live values:

        ./target/release/argamak --ble IOS-Vlink --record ~/first-read/3-live.txt live rpm coolant_temp vehicle_speed --samples 5

   **Good:** 0 rpm, 0 km/h, and a coolant temperature that fits the weather or the last drive.
7. Let Argamak write the report. Put in your own car and year:

        ./target/release/argamak --ble IOS-Vlink --record ~/first-read/4-report.txt report --car "Opel Corsa F 1.2" --year 2021 --adapter "Vgate iCar Pro 2S"

   The report is on the screen only. Copy it into a file in the same folder.

8. Do step 5 once more, with another file name. The same codes twice are worth more than once.

**Go on only if** steps 4 to 8 ended as they say and no new warning light is on.

## At the car: the full reading

This takes everything the car gives into one file: the VIN and serial numbers, fault codes, the values kept with a
fault, the car's own tests and all live values. It can take a few minutes; some answers need a second each. The engine
stays off.

9. The standard part, without any module:

        ./target/release/argamak --ble IOS-Vlink --record ~/first-read/5-full.txt full-read --out ~/first-read/5-full.json

   **Good:** the adapter is `whole`, and the other parts are `whole` or `incomplete`. A part that is `not read` says
   why; for the freeze frame that is normal in a car without a stored fault. None of this is a reason to stop.
10. One module, the body computer of an Opel Corsa F. For another car leave this and the next step out:

        ./target/release/argamak --ble IOS-Vlink --profile psa-aee2010 --record ~/first-read/6-bsi.txt full-read --out ~/first-read/6-bsi.json --module bsi

    **Good:** an identification and fault codes for `bsi`. If it did not answer, the adapter probably does not reach the
    pins this module is on, and it needs a bridge cable. That is a result too: do not try others today.
11. The multimedia unit, only if step 10 got an answer:

        ./target/release/argamak --ble IOS-Vlink --profile psa-aee2010 --record ~/first-read/7-ivi.txt full-read --out ~/first-read/7-ivi.json --module ivi

12. **Ignition off.** Unplug the adapter; it can drain the battery.
13. Start the engine and look at the dashboard. No warning light may be on that was not on before.

Settings are read only with a copy of the PyPSADiag definitions. If you have one, add `--zones-dir` and its `json`
folder to steps 10 and 11. Without it the text says that settings are not offered.

**At any time:** if a warning light comes on or the car behaves oddly, switch the ignition off, unplug the adapter and
stop for today. Write down which step it was.

## If it does not work

| What you see | What to do |
|---|---|
| no `ble:` line | Ignition on? Phone app closed? Unplug the adapter, wait ten seconds, plug it in, scan again |
| the file is there already | Nothing was sent. Give the file that is named another name |
| Bluetooth is not allowed | Allow the terminal in the system settings, then open a new terminal |
| does not offer a known OBD adapter service | Stop. Keep the whole line, it says what is missing |
| the car did not answer | Ignition on, dashboard lit? Try step 4 once more with another file name, then stop. Do not try other car profiles |
| `full-read` stops half way | Keep the file: it has everything up to that step, and says `"finished": false`. Try once more with another file name |
| not sent, because the connection was uncertain | Run the same command again with another file name. If it happens twice, stop |

**Without Bluetooth LE.** Pair `Android-Vlink` in the Bluetooth settings (PIN 1234, or 0000), look for its port with
`./target/release/argamak ports`, and put `--port /dev/cu.NAME` in the place of `--ble IOS-Vlink`.

## Afterwards

The `.txt` files in `~/first-read` hold the talk with the adapter: what was sent, what came, and when. The VIN, serial
numbers and settings are left out and written as `xx`. Fault codes and live values are in them. A command does not write
over a file, so a second try needs another name.

**The `.json` files are for you alone.** They hold the VIN, the serial numbers and the settings as they are. Only your
user can open them. Do not send them, and do not put them into a shared folder.

Read the report and a recording yourself before you share them. Then compare the fault codes with a second tool, and
send the report as [CONTRIBUTING.md](../CONTRIBUTING.md) says, good or bad.

**Not on the first day:** the brakes, the airbag and the steering (`--module abs`, `airbag`, `steering`), a car profile
that is not made for your car, a bridge cable, a running engine.
