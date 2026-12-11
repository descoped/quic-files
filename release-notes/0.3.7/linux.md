Links keep going in the background in the Flatpak, say when they have ended, and many fixes from a full code review.

- **In the background (Flatpak):** closing the window while links run, files are on their way or an invite waits keeps QuicFiles going under Background Apps until they are done; clicking a notification after QuicFiles has ended opens it again.
- **An ended link says so:** the recipient's open download page turns its button into a grey "No longer available" with the reason (used up, expired, stopped) as soon as the link ends, even when someone else used it up. A fresh visit shows the same.
- **Download progress:** a link's card shows how far a download has come, and QuicFiles tells you when someone types a wrong passphrase.
- **Only what you shared goes out:** a folder inside a shared folder, swapped for a link to somewhere else while QuicFiles reads it, no longer leads to a file from elsewhere being sent.
- **Stop says stopped:** a link you stop is no longer sometimes shown as failed, a link whose tunnel dies ends instead of looking alive, and "downloading now" no longer gets stuck.
- **Direct transfers:** a file changed after you chose it ends the transfer with the reason; a dropped send to a contact shows the transfer key again, with the reason beside it; Not the Same puts the invite back; a new code to compare is always asked.
- **Updates:** after an update, QuicFiles replaces the older sharing service when nothing is shared, and a sharing service that stops answering is given up on instead of hanging the app.
