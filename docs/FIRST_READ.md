# First reading with a Vgate iCar Pro 2S

One page, in order: first a short standard reading, then a full one. It only reads, and has never been done before: this
is the first time Argamak meets a real adapter and a real car. All times here are estimates, about twenty minutes for
the whole page. If a step does not end as it says here, stop there. What you have by then is already useful.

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

**After each step from 5 on** run this. It must print nothing. It finds an error on the way, or a busy unit, that a later
try has covered and the screen does not show. Stop if it names a file:

        grep -lE "ERROR|BUFFER FULL|STOPPED|BUS BUSY|LV RESET|given up|7F 0[37A] 21" ~/first-read/*.txt

Every command ends by itself. Most questions are answered in about a second, and none is waited for longer than half a
minute, but one command asks many. Wait for it: Ctrl-C loses the whole result, and in the full reading the part that is
being read. The recording keeps every answer that was finished by then.

Read the text and do not rely on the exit status. `status`, `dtc`, `live` and `full-read` end with 3 when a part is missing
or not certain, and with 1 when there is no result at all. `report` ends with 0 also when the car did not answer.

If the name of your adapter has a space in it, put it in quotes everywhere: `--ble "iCar Pro"`.

## At the car: the standard reading

Park on level ground with the parking brake on, away from other cars, better 30 metres than 10: Bluetooth reaches the
adapter of a neighbour too, and Argamak knows an adapter only by its name. Then:

1. **Ignition off.** Run `./target/release/argamak ports --scan` before the adapter is plugged in, and write down each line
   that begins with `ble:`. Those adapters are in other cars. Then plug yours into the OBD socket.
2. **Ignition on, engine off.** The dashboard has to be lit. With a start button, press it without the brake or clutch.
   With the ignition off the car stays silent and every answer below is an error such as `NO DATA`,
   `CAN ERROR` or `UNABLE TO CONNECT`.
3. Look for the adapter. Nothing is connected yet:

        ./target/release/argamak ports --scan

   **Good:** one `ble:` line that was not there in step 1, such as `ble: IOS-Vlink`. That is yours. If it has another
   name, use that one below.
   **Stop** if there is no new line. The text says whether Bluetooth itself works. Stop also if the name of yours was there
   in step 1: another car has the same adapter, and Argamak would connect to either. Park somewhere else.
4. Ask the adapter and the car how they are:

        ./target/release/argamak --ble IOS-Vlink --record ~/first-read/1-status.txt status

   **Good:** `source: vehicle`, a voltage of about 12 V, and `car: answers`. macOS may ask to pair the adapter: accept.
   **Stop** if the source is `simulator`, or if there is an error.
5. Read the fault codes:

        ./target/release/argamak --ble IOS-Vlink --record ~/first-read/2-dtc.txt dtc

   **Good:** a list or `no codes` for `stored` and `pending`. This takes about 10 to 20 seconds: Argamak reads the three
   lists, listens for two seconds and reads them all again, and once more when the two readings differ.
   **Normal:** an `ERROR` for `permanent` alone that says `NO DATA`, `did not answer` or `refused`. Many cars do not give
   that list. `refused: busy` is not normal: another tool may be talking to the car. Close other car apps and stop.
   **Stop** at any other `ERROR`, also for `permanent`: `CAN ERROR`, `DATA ERROR` or a lost connection means that something
   went wrong on the way.
   `NOT KNOWN, but P0171, seen, though not in two readings` is a result too: the code may be there, and is not certain.
6. Read live values:

        ./target/release/argamak --ble IOS-Vlink --record ~/first-read/3-live.txt live rpm coolant_temp vehicle_speed --samples 5

   **Good:** 0 rpm, 0 km/h, and a coolant temperature that fits the weather or the last drive, each with `count 5`.
   **Stop** if a line says that readings failed: a mean of fewer than five hides that.
7. Let Argamak write the report. Put in your own car and year:

        ./target/release/argamak --ble IOS-Vlink --record ~/first-read/4-report.txt report --car "Opel Corsa F 1.2" --year 2021 --adapter "Vgate iCar Pro 2S"

   **Good:** `did not answer` names nothing but what was already missing in steps 5 and 6.
   The report is on the screen only. Copy it into a file in the same folder.

8. Do step 5 once more, with another file name such as `4-dtc-again.txt`. It shows whether a new connection gives the same
   lists.

**Go on only if** steps 4 to 8 ended as they say and no new warning light is on.

**How often the car is asked.** Steps 5, 7, 8, 9, 10 and 11 each ask the whole car for the stored, the pending and the
permanent codes, each list two or three times. By step 9 that is 8 to 12 times for each list, with steps 10 and 11 it is
12 to 18. A unit of the brakes, the airbag or the steering that answers such questions is asked as often, and in rare
cases reading alone has upset one ([SAFETY.md](SAFETY.md#reading-is-not-the-same-as-doing-nothing)). The more careful
way is to stop after step 9, go on with step 12, and leave steps 10 and 11 for another day.

## At the car: the full reading

This takes everything the car gives into one file: the VIN and serial numbers, fault codes, the values kept with a
fault, the car's own tests and all live values. It can take some minutes: each question needs about a second, and some are
asked twice. The engine stays off.

9. The standard part, without any module:

        ./target/release/argamak --ble IOS-Vlink --record ~/first-read/5-full.txt full-read --out ~/first-read/5-full.json

   **Good:** `adapter and car` is `whole`, and the other parts are `whole`, `incomplete` or `not offered`. `fault codes` is
   `incomplete` when the car does not give the permanent list. A part that is `not read` says why; for the freeze frame
   that is normal in a car without a stored fault. None of this is a reason to stop.
   **Look at the VIN** in the part `vehicle` of `5-full.json`: it has to be that of your car. Up to here only the name of the
   adapter said so, and two adapters can have the same. If it is another one, stop: all results are of another car.
10. Optional, and just as good on another day: one module, the body computer of an Opel Corsa F. For another car leave this
    and the next step out:

        ./target/release/argamak --ble IOS-Vlink --profile psa-aee2010 --record ~/first-read/6-bsi.txt full-read --out ~/first-read/6-bsi.json --module bsi

    **Good:** `bsi, identification` and `bsi, fault codes` are `whole` or `incomplete`. `bsi, settings` is `not offered`, see
    below. If the module did not answer, the adapter may not reach the pins this module is on, and need a bridge cable. That
    is a result too: do not try others today.
11. Optional too: the multimedia unit, only if step 10 got an answer. It is good in the same way:

        ./target/release/argamak --ble IOS-Vlink --profile psa-aee2010 --record ~/first-read/7-ivi.txt full-read --out ~/first-read/7-ivi.json --module ivi

    **If the unit refused something** in step 10 or 11, a part is `not read` or `incomplete`. A refusal is a result, and
    leaving it at that is fine. Where a special diagnostic session of this one unit may help, the file names the option:
    `--special-session bsi` in step 10, `--special-session ivi` in step 11. It changes no setting and ends by itself
    ([SAFETY.md](SAFETY.md#the-special-session)), and nothing opens it without the option. The owner of the car decides. If
    the car is not yours, ask first. With a yes, run the same step once more now, with the option and other file names. The
    adapter is still plugged in and the engine still off. This asks for the three lists again.

    **Settings** are read only with a copy of the PyPSADiag definitions. If you have one, add `--zones-dir` and its main
    folder to steps 10 and 11: the one that holds the folder `json`, not `json` itself. Without it the text says that
    settings are not offered, unless `ARGAMAK_ZONES_DIR` names one.

12. **Ignition off.** Then unplug the adapter; it can drain the battery.
13. Start the engine and look at the dashboard. No warning light may be on that was not on before.

**At any time:** if a warning light comes on or the car behaves oddly, switch the ignition off, unplug the adapter and
stop for today. Write down which step it was.

## If it does not work

| What you see | What to do |
|---|---|
| no new `ble:` line | Ignition on? Phone app closed? Switch the ignition off, unplug the adapter, wait ten seconds, plug it in, switch the ignition on, scan again |
| more than one device has that name | Nothing was connected. Another car has the same adapter: stop, and park somewhere else |
| the file is there already | Nothing was sent. Give the file that is named another name |
| Bluetooth is not allowed | Allow the terminal in the system settings, then open a new terminal |
| does not offer a known OBD adapter service | Stop. Keep the whole line, it says what is missing |
| the car did not answer | Ignition on, dashboard lit? Try step 4 once more with another file name, then stop. Do not try other car profiles |
| `full-read` stops half way | Keep the file: it has everything up to that step, and says `"finished": false`. Try once more with another file name |
| `NOT KNOWN` or `INCOMPLETE` at a list of codes | Readings differed or something is missing; the text says what. Keep it, do step 8, and compare. Do not take it for "no codes" |
| not sent, because the connection was uncertain | Run the same command again with another file name. If it happens twice, stop |

**Without Bluetooth LE.** Pair `Android-Vlink` in the Bluetooth settings (PIN 1234, or 0000), look for its port with
`./target/release/argamak ports`, and put `--port /dev/cu.NAME` in the place of `--ble IOS-Vlink`.

## Afterwards

The `.txt` files in `~/first-read` hold the talk with the adapter: what was sent, what came, and when. The VIN, serial
numbers and settings are left out and written as `xx`; now and then something harmless is too. Fault codes and live values
are in them. A command does not write over a file, so a second try needs another name.

**The `.json` files are for you alone.** They hold the VIN, the serial numbers and the settings as they are. Only your
user can open them. Do not send them, and do not put them into a shared folder.

Read the report and a recording yourself before you share them. Then compare the fault codes with a second tool, and
send the report as [CONTRIBUTING.md](../CONTRIBUTING.md) says, good or bad.

**Not on the first day:** the brakes, the airbag and the steering (`--module abs`, `airbag`, `steering`), a car profile
that is not made for your car, a bridge cable, a running engine.
