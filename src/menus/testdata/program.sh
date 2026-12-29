#!/bin/sh
# Stands for every program that a menu starts. A test links it under the name of the program into
# its directory (`Bench` in `test.rs`). It writes down how it was called and then does what the test
# put into `<name>.sh`. A link, because a script that was just written can still be open for writing
# in a process of another test, and then it does not start.
dir=$(dirname "$0")
name=$(basename "$0")
printf '%s\n' "$*" >>"$dir/$name.calls"
[ ! -e "$dir/$name.sh" ] || . "$dir/$name.sh"
