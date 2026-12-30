# Looking for a version when the network arrives: design

## Intent

Kyra looks for a new version when it opens and every 24 hours. Without a network it tries three times more and gives
up until the next day, and it never learns that the network came back. It should find a version soon after there is one.

## Behavior

- Kyra looks by itself at three moments: when it opens, when the network comes back and when its window comes to the
  front. They replace the 24 hour timer: nothing asks on a clock.
- After a look that ended well, however it was asked, those moments do nothing for one hour.
- A look of its own that fails says nothing and is tried again after 1, 5 and 30 minutes, since the system may say that
  there is a network some seconds before it works. The network coming back does not wait for those tries. The window
  coming to the front does, while there is one to come.
- One look of its own at a time. If the network comes back during one that then fails, it looks again at once.
- The notice opens by itself, maybe while the person types: Enter does nothing in it. Over an update under way it does
  not open by itself.
- With the switch in Settings off, none of these moments looks, nor counts as a look.
- "Check for updates" in Settings always looks, and says what happened.

## Telling that there is no internet

- When the network goes, a notice says "No internet connection", with the red edge of a problem. It stays while there is
  none, or until it is closed. Also when Kyra opens without a network, on macOS.
- When it comes back, "Internet connection restored" takes its place, with a green edge, and goes after 6 seconds.
- A cut of less than 3 seconds shows nothing: changing from one Wi-Fi to another is one.
- It is about the route the system has: a Wi-Fi whose router has no internet is not told. A route the system would only
  open when something asks for it, as some VPNs do, counts as none.
- The switch in Settings is about looking for versions, and does not turn this off.

## Non-goals

A system notification: the dialog already opens once per version. A count of the versions there are.

## Approaches

1. **The `online` event of the window (chosen for Linux).** A few lines. On macOS it does not come: in a real window,
   with the network turned off and on, nothing was heard. On Linux it has not been tried yet.
2. **The system's own monitor (chosen for macOS).** The Network framework tells when there is a network, and Kyra
   passes on to its window that it went or came back.
3. Trying more often after a failure. It asks on a clock, and still learns late.
