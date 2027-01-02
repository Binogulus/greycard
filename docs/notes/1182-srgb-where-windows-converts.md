# §1182. sRGB where Windows converts (2027-01-02)

Under HDR or Auto Color Management, Windows converts an ordinary
window from sRGB to the panel itself, so "System" should send sRGB. We
asked `ColorProfileGetDisplayDefault` first even then, believing it
answered only for an app set to "Use legacy display ICC color
management" (§968). It answers without that setting too: on a laptop
with Auto Color Management on, its factory profile was applied by us
and then converted again by Windows, and the window no longer matched
the export.

So the state is now asked first, and with it on no profile is used.
Windows 11 24H2 and later give the color mode in use (SDR, wide color,
or HDR) in `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2`, and we go by
that: the laptop's report named only `wideColorEnforced`, and its
Windows is new enough to answer. An older Windows refuses the call,
and there we read `advancedColorEnabled`, which is set under both.
§968 also took `wideColorEnforced` for Auto Color Management, but since
Windows 11 22H2 that bit is set on an ordinary SDR screen with both
off (Kodi's findings, xbmc/xbmc#26140), where the profile is needed.

The legacy setting still needs the profile, since Windows then takes
our output as already in the display's space. We read the setting
itself: the `TRANSFORMLEGACYCOLORMANAGED` layer, under
`AppCompatFlags\Layers` by the program's path, or in `__COMPAT_LAYER`.
Comparing `GetICMProfileW` with the display default would not do: with
the setting on Windows makes up a profile, whose name need not match,
and under HDR the device context can name the display's profile with
the setting off. Microsoft does not document the layer's name. If it
is wrong, the legacy case gets sRGB, and the profile can still be
picked under File.

Outside Advanced Color the order is as it was. A Windows 11 SDR
display without a display default now has its device context asked, as
§968 meant; the wrong bit had skipped it.

Such a monitor now has no profile where it had one, so `Monitor` says
it is `converted`. A pin on it holds, and it keeps its place as the
primary, rather than another monitor's profile being used for it.

The choices are tested on Linux. None of this has run on Windows. The
state is read at the start, so a switch flipped in Windows while
greycard is open waits for a restart. The log has the mode and the
bits of each display, so a report can settle what we could not.
