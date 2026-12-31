#!/bin/sh
# Turns the output of `cargo test` into a Markdown table (D135): one row per
# test file, then the names of any failed tests. Reads the log given as $1.
set -eu
awk '
/^ *Running / {
    # "Running tests/kernel_boot.rs (target/debug/deps/kernel_boot-...)"
    name = $2
    if ($2 == "unittests") name = $3
    match($0, /deps\/[^-]*/)
    crate = substr($0, RSTART + 5, RLENGTH - 5)
    current = (name ~ /^src\//) ? crate " (unit tests)" : name
}
/^ *Doc-tests / { current = $2 " (doc tests)" }
/^test result: / {
    k = split($0, f, /[ ;.]+/)
    p = x = g = 0
    for (i = 1; i < k; i++) {
        if (f[i+1] == "passed") p = f[i]
        if (f[i+1] == "failed") x = f[i]
        if (f[i+1] == "ignored") g = f[i]
    }
    if (p + x + g > 0) {
        rows[++n] = sprintf("| %s | %d | %d | %d |", current, p, x, g)
        tp += p; tx += x; tg += g
    }
}
/^test .* \.\.\. FAILED$/ { failed[++m] = $2 }
END {
    print "## Test results"
    print ""
    print "| Tests | Passed | Failed | Ignored |"
    print "|---|---:|---:|---:|"
    for (i = 1; i <= n; i++) print rows[i]
    printf("| **All** | **%d** | **%d** | **%d** |\n", tp, tx, tg)
    if (m > 0) {
        print ""
        print "### Failed"
        print ""
        for (i = 1; i <= m; i++) print "- `" failed[i] "`"
        print ""
        print "The serial output of each failed boot is attached to this run as `failed-boots`."
    }
}' "$1"
