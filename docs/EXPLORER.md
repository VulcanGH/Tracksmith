# Tracksmith Edit in File Explorer

In Tracksmith, go to **Settings → Windows** and enable **Explorer context
menu**. If the setting was already on before upgrading, turn it off and back
on once to register the new command.

In Windows 11, hold **Shift** while right-clicking an MKV or MKA, then select
**Tracksmith Edit**. You can also use **Show more options** on the first menu.
**Open in Tracksmith** opens the file in Editor for review.

**Tracksmith Edit** waits for the same analysis as Editor, applies the active
profile's automatic rules, and saves and verifies the metadata in place. If
the profile uses manual application or there are no changes, the command
leaves the file untouched. The command runs without opening a browser and
reports failures in a Windows dialog. Per-file save records are written under
`operations` in Tracksmith's configuration directory.

For a local test, use a copy of a file whose metadata would change under your
active profile. The same action is available as
`tracksmith.exe --edit -- "C:\Videos\Example.mkv"`.
