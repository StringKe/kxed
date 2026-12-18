# Prompts the browser runtime builds itself. Layout::document writes each notice entry onto the page root as data-livecell-<key without the livecell- prefix>; an application catalog entry with the same key and locale wins.
# livecell-notification-close labels the close button of the default notification renderer.

livecell-expired-title = This page has expired
livecell-expired-message = This page can no longer stay in sync with the server and cannot be used. Reload the page to continue.
livecell-expired-action = Reload
livecell-leave-title = You have unsaved changes
livecell-leave-message = If you leave this page, these changes will be lost.
livecell-leave-stay = Stay on page
livecell-leave-discard = Leave
livecell-limit-title = Too much to submit at once
livecell-limit-message = This submission is larger than the server accepts in one request. Your input is still on the page. Submit fewer changes at a time.
livecell-limit-dismiss = OK
livecell-command-failed-title = The action did not complete
livecell-command-failed-message = The server did not confirm this action, so your changes may not be saved. Your input is still on the page. Check your connection and try again.
livecell-command-failed-retry = Retry
livecell-command-failed-dismiss = Dismiss
livecell-command-unsent-title = The action was not sent
livecell-command-unsent-message = The page was reconnecting, so this action was not sent to the server. Your input is still on the page. Try again once the page is back.
livecell-command-waiting-title = Still waiting for the server
livecell-command-waiting-message = The action was sent, but the server has not confirmed it yet. Your input is still on the page.
livecell-copy-done = Copied
livecell-copy-failed = Could not copy. Select the text and copy it by hand.
livecell-copy-dismiss = Dismiss
livecell-notification-close = Close notification
