#!/bin/sh
# Collects what `argamak headunit check` needs to know about the head unit of a BMW or MINI.
#
# Run it on the head unit and keep what it prints. From your computer, without leaving a file on the
# unit:  ssh root@UNIT sh -s < collect.sh > report.txt
#
# It only reads. It writes no file, lists no process, does not touch the authentication chip, opens no
# connection and prints nothing of a rule file. A folder given as the first word is read instead of /,
# which the tests use.
#
# Each line of the report is a key, then "ok", "absent" or "failed", then a value, with tabs between.
# "absent" is said only when the folder it would be in could be read. For a device file /dev also has
# to have its null device: an empty /dev, as in a copy of the files of a unit, says nothing.

LC_ALL=C
export LC_ALL

root=${1:-}
if [ -n "$root" ] && [ ! -d "$root" ]; then
    echo "there is no folder $root" >&2
    exit 1
fi
root=${root%/}
count=0

say() {
    printf '%s\t%s\t%s\n' "$1" "$2" "$3"
    count=$((count + 1))
}

# A value as a record. Every character that is not plain printable ASCII becomes a space, so that no
# value can end its line or make up a field. One that is empty or very long has failed: a cut value
# could be taken for a whole one.
value() {
    if [ -z "$2" ] || [ "${#2}" -gt 1000 ]; then
        say "$1" failed ''
        return
    fi
    case $2 in
        *[![:print:]]*) ;;
        *)
            say "$1" ok "$2"
            return
            ;;
    esac
    rest=$2
    safe=
    while [ -n "$rest" ]; do
        after=${rest#?}
        one=${rest%"$after"}
        case $one in
            [[:print:]]) safe=$safe$one ;;
            *) safe="$safe " ;;
        esac
        rest=$after
    done
    say "$1" ok "$safe"
}

# For a path that is not there: "absent" when the nearest folder above it can be read.
missing() {
    above=${1%/*}
    while [ -n "$above" ] && [ ! -e "$above" ]; do
        above=${above%/*}
    done
    above=${above:-/}
    if [ -d "$above" ] && [ -r "$above" ] && [ -x "$above" ]; then
        echo absent
    else
        echo failed
    fi
}

present() {
    if [ -e "$2" ]; then
        say "$1" ok ''
    else
        say "$1" "$(missing "$2")" ''
    fi
}

# A device file that is not there is only "absent" when /dev is set up.
device() {
    if [ -e "$2" ] || [ -e "$root/dev/null" ]; then
        present "$1" "$2"
    else
        say "$1" failed ''
    fi
}

# An empty /sys says nothing about what the unit has.
present_in_sys() {
    if [ -d "$root/sys/class" ]; then
        present "$1" "$2"
    else
        say "$1" failed ''
    fi
}

first_line() {
    if [ ! -e "$2" ]; then
        say "$1" "$(missing "$2")" ''
    elif [ -f "$2" ] && [ -r "$2" ]; then
        line=
        IFS= read -r line 2>/dev/null < "$2"
        value "$1" "$line"
    else
        say "$1" failed ''
    fi
}

cpu_features() {
    file=$root/proc/cpuinfo
    if [ ! -e "$file" ]; then
        say cpu_features "$(missing "$file")" ''
    elif [ ! -f "$file" ] || [ ! -r "$file" ]; then
        say cpu_features failed ''
    else
        line=
        while IFS= read -r line || [ -n "$line" ]; do
            case $line in
                Features*:*)
                    line=${line#*:}
                    value cpu_features "${line# }"
                    return
                    ;;
            esac
        done 2>/dev/null < "$file"
        say cpu_features absent ''
    fi
}

# The USB network driver: loaded, built in, or a module that can be loaded. "absent" only after a look
# at every place that could show it.
ncm() {
    loaded=$root/sys/module/cdc_ncm
    bound=$root/sys/bus/usb/drivers/cdc_ncm
    if [ -d "$loaded" ] || [ -d "$bound" ]; then
        say ncm ok ''
        return
    fi
    if [ ! -d "$root/sys/class" ] || [ "$(missing "$loaded")" = failed ] || [ "$(missing "$bound")" = failed ]; then
        say ncm failed ''
        return
    fi
    modules=$root/lib/modules
    if [ ! -d "$modules" ]; then
        say ncm "$(missing "$modules")" ''
        return
    fi
    # Which modules belong to this kernel is not known without its version.
    if [ -z "$release" ]; then
        say ncm failed ''
        return
    fi
    module=$modules/$release/kernel/drivers/net/usb/cdc_ncm.ko
    for one in "$module"*; do
        if [ -e "$one" ]; then
            say ncm ok ''
            return
        fi
    done
    for list in "$modules/$release/modules.builtin" "$modules/$release/modules.dep"; do
        if [ -e "$list" ]; then
            if [ ! -f "$list" ] || [ ! -r "$list" ]; then
                say ncm failed ''
                return
            fi
            line=
            while IFS= read -r line || [ -n "$line" ]; do
                case $line in
                    *cdc_ncm.ko*)
                        say ncm ok ''
                        return
                        ;;
                esac
            done 2>/dev/null < "$list"
        elif [ "$(missing "$list")" = failed ]; then
            say ncm failed ''
            return
        fi
    done
    say ncm "$(missing "$module")" ''
}

# The C library names its version in its file name.
libc() {
    lib=$root/lib
    other=$lib/arm-linux-gnueabihf
    if [ ! -d "$lib" ]; then
        say libc "$(missing "$lib")" ''
        return
    fi
    if [ ! -r "$lib" ] || [ ! -x "$lib" ]; then
        say libc failed ''
        return
    fi
    version=
    many=
    for one in "$lib"/libc-*.so "$other"/libc-*.so; do
        [ -e "$one" ] || continue
        one=${one##*/libc-}
        one=${one%.so}
        if [ -n "$version" ] && [ "$version" != "$one" ]; then
            many=yes
        fi
        version=$one
    done
    if [ -n "$many" ]; then
        say libc failed ''
    elif [ -n "$version" ]; then
        value libc "$version"
    elif [ -e "$lib/libc.so.6" ] || [ -e "$other/libc.so.6" ]; then
        say libc failed ''
    elif [ -d "$other" ] && [ ! -r "$other" ]; then
        say libc failed ''
    else
        say libc absent ''
    fi
}

# Whether the root file system is read only. The last line about it is the one that counts.
root_mode() {
    mounts=$root/proc/mounts
    if [ ! -e "$mounts" ]; then
        say root_mode "$(missing "$mounts")" ''
        return
    fi
    if [ ! -f "$mounts" ] || [ ! -r "$mounts" ]; then
        say root_mode failed ''
        return
    fi
    mode=
    point=
    while read -r _ point _ options _ || [ -n "$point" ]; do
        if [ "$point" = / ]; then
            case ",$options," in
                *,ro,*) mode=ro ;;
                *,rw,*) mode=rw ;;
                *) mode= ;;
            esac
        fi
    done 2>/dev/null < "$mounts"
    if [ -n "$mode" ]; then
        say root_mode ok "$mode"
    else
        say root_mode failed ''
    fi
}

# Free KB of the file system that holds a folder.
space() {
    if [ ! -d "$2" ]; then
        say "$1" "$(missing "$2")" ''
        return
    fi
    free=$(df -P -k "$2" 2>/dev/null | { read -r _ && read -r _ _ _ kb _ && printf '%s' "$kb"; })
    case $free in
        '' | *[!0-9]*) say "$1" failed '' ;;
        *) say "$1" ok "$free" ;;
    esac
}

printf 'argamak-headunit-report 1\n'

if machine=$(uname -m 2>/dev/null); then
    value machine "$machine"
else
    say machine failed ''
fi
cpu_features
osrelease=$root/proc/sys/kernel/osrelease
first_line kernel "$osrelease"
release=
if [ -f "$osrelease" ] && [ -r "$osrelease" ]; then
    IFS= read -r release 2>/dev/null < "$osrelease"
fi
present_in_sys usb "$root/sys/bus/usb/devices"
# Only whether the device file is there: the chip behind it is not opened.
device i2c0 "$root/dev/i2c-0"
ncm
device tun "$root/dev/net/tun"
libc
first_line software "$root/etc/version"
present_in_sys wifi "$root/sys/class/net/wlan0"
# Only whether the file is there: nothing of it is read.
present apple_rule "$root/etc/udev/rules.d/99-ipod.rules"
root_mode
space free_system_kb "$root/"
space free_data_kb "$root/var"

printf 'end %s\n' "$count"
