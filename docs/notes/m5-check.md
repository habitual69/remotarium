# M5 check, 2026-12-25

The debug app for x86 on an emulator with Android TV 14 (1920x1080), operated only with the keys of a remote control. The cloud was a WebDAV server on the computer, run by rclone 1.74.3. The app contains rclone 1.76.1.

| Check | Result |
|---|---|
| Send remotes from the desktop engine to the TV with its code | They arrive. A wrong code is refused. A remote that leads to a folder of the computer is named and left out |
| Folders, and back | The focus returns to where one came from |
| Film named `Goa trip #1 100% é.mkv` with an `.srt` beside it | Plays with subtitles, also after skipping and after coming back later |
| Stop the server during a film | After about a minute "The connection broke off." with "Try again", which goes on at the same place |
| A film that this device can't decode | A message, and "Open with…" |
| Photos | Left and right show the next one |
| Rename and delete | Work. Deleting asks first, counts what is in a folder, and starts at "Cancel" |
| Download a folder and press Home | It goes on, and the service ends when it is done |
| Kill the app | rclone ends too. The place in the film is kept |
| Open a text file in another app | It shows the content without a download |
| A screen the size of a phone, by touch | One column. Long press opens the menu |
| Packages for arm64-v8a, armeabi-v7a, x86_64 and x86 | They build. Only x86 was started |

`AppTest` (10 tests) repeats most of this on a device with a cloud of its own, and also checks an encrypted `rclone.conf` and Android's file picker (off at first, read only, never the app's own files).

**Not checked:** a real TV or phone, any ARM device, Android versions other than 14 (the app is meant for 8 and newer), a real cloud service, sending over a real network, the picker with another app, `Open with…` with a real player, a signed package, and the CI job that builds the app.
