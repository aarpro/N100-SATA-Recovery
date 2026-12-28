package main

import (
	"strings"
	"testing"
)

func TestBootPortMask(t *testing.T) {
	const bdf = "0000:00:17.0"
	const prefix = "[    1.054] ahci " + bdf + ": "
	const one = prefix + "1/1 ports implemented (port mask 0x1)"
	const two = prefix + "2/2 ports implemented (port mask 0x3)"
	for _, tc := range []struct{ log, want string }{
		{one, "0x01"}, {strings.Replace(one, "1/1", "1/2", 1), "0x01"},
		{two + "\n" + two, "0x03"},
		{strings.Replace(one, bdf, "0000:00:12.0", 1), ""},
		{one + "\n" + two, ""}, {strings.Replace(two, "0x3", "0x1", 1), ""},
		{strings.Replace(one, "0x1", "0x11", 1), ""}, {"", ""},
		{"ata2: SATA link down", ""},
	} {
		got := bootPortMask(tc.log, bdf)
		if (tc.want == "" && got != "") || !strings.HasPrefix(got, tc.want) {
			t.Fatalf("%q: %q", tc.log, got)
		}
	}
}
