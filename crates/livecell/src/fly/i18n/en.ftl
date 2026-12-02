## Page actions

fly-create = Create
fly-save = Save
fly-cancel = Cancel
fly-edit = Edit
fly-view = View
fly-delete = Delete
fly-more = More
fly-try-again = Try again
fly-back-to = Back to { $resource }
fly-back-up = Up one level
fly-back-home = Back to home
fly-page-not-found = Page not found
fly-page-not-found-description = The link may be out of date, or the address was mistyped.
fly-clear-filters = Clear filters
fly-create-heading = New { $resource }
fly-edit-title = Edit { $resource }
fly-edit-heading = Edit { $record }
fly-view-heading = { $resource } details
fly-delete-confirm = Delete this { $resource_inline }?
fly-delete-irreversible = This cannot be undone.
fly-delete-recoverable = You can restore it from the trash.
fly-trash-open = Trash
fly-trash-heading = Deleted { $resource }
fly-restore = Restore
fly-restore-selected = Restore selected
fly-form-limit = This submission is larger than the server accepts in one request. Your input is still on the page. Submit fewer changes at a time, for example by adding detail rows in several steps.

## Notifications

fly-created = { $resource } created
fly-saved = { $resource } saved
fly-deleted = { $resource } deleted
fly-restored = { $count ->
    [one] { $resource } restored
   *[other] { $count } records restored
}
fly-bulk-restore-stopped = Restore stopped at record { $id }. { $restored } restored. { $unattempted } not attempted. { $error }
fly-bulk-reselect = Select the records again to retry.
fly-action-completed = Action completed
fly-action-denied = You do not have permission to use this feature; ask your administrator for access
fly-operation-denied = You do not have permission to view or change these records; ask your administrator for access
fly-operation-not-implemented = This operation is not available yet

## Page states: empty, denied, invalid and failed are kept apart

fly-list-empty-title = Nothing here yet
fly-list-empty-description = New records appear here once they are added.
fly-list-empty-readonly-description = Records appear here when there are any.
fly-list-no-match = No matching records
fly-list-no-match-description = Change or clear the filters to see more results.
fly-trash-empty = Trash is empty
fly-trash-empty-description = Deleted records appear here and can be restored.
fly-record-not-found = Record not found
fly-record-id-missing = The link does not say which record to open; go back to the list and select one
fly-access-denied = Access denied
fly-invalid-request-title = Invalid request
fly-invalid-request = This link or submission cannot be processed; go back and try again
fly-load-failed = Unable to load
fly-dashboard-timeout = Loading timed out
fly-panel-denied = Panel access denied
fly-search-label = Search records
fly-search-placeholder = Search records
fly-search-placeholder-scope = Search { $scope }
fly-search-nothing = No matching records. You can search: { $scope }
fly-search-scope-separator = {", "}
fly-search-failed = Could not search here. Try again later
fly-search-incomplete = Some results may be missing
fly-search-incomplete-detail = Access to some lists could not be confirmed. Try again later
fly-notifications-title = Notifications
fly-notifications-unread = { $count ->
    [one] Notifications, 1 unread
   *[other] Notifications, { $count } unread
}
fly-notifications-unread-badge = Unread
fly-notifications-read = Mark as read
fly-notifications-read-all = Mark all as read
fly-notifications-open = View
fly-notifications-more = Load more
fly-notifications-empty = No notifications
fly-notifications-empty-detail = New notifications for you appear here
fly-notifications-failed = Notifications could not be loaded. Try again
fly-notifications-update-failed = Could not update notifications. Try again

## Export and import

fly-export = Export
fly-import = Import
fly-export-too-many = Export is limited to 10,000 rows; narrow the filters and export again
fly-transfer-failed = Export or import not completed
fly-transfer-back = Back to the list
fly-import-heading = Import { $resource }
fly-import-help = Upload a UTF-8 CSV file whose first row names the columns: { $fields }. At most { $rows } rows and 2 MiB. Each row is created on its own, so a failed row does not stop the others.
fly-import-file = CSV file
fly-import-submit = Import
fly-import-again = Import another file
fly-import-created = { $count ->
    [one] 1 { $resource } imported
   *[other] { $count } records imported
}
fly-import-failed-rows = { $count ->
    [one] 1 row was not imported
   *[other] { $count } rows were not imported
}
fly-import-row-failed = Row { $line }: { $message }
fly-import-stopped = Import stopped at row { $line } because the service is unavailable; rows after it were not tried. Import them again later.
fly-import-ignored-columns = These columns are not form fields and were ignored: { $columns }
fly-import-row-width = This row has a different number of columns from the header row
fly-import-field-error = { $field }: { $message }
fly-import-no-columns = No column matches a form field; name the columns after the fields: { $fields }
fly-import-too-large = The file is larger than 2 MiB; split it into smaller files
fly-import-upload-too-large = The upload is larger than the server accepts; split the file into smaller files
fly-import-too-many-rows = The file has more than { $rows } rows; split it into smaller files
fly-import-no-header = The file is empty; the first row must name the columns
fly-import-blank-column = A column in the header row has no name
fly-import-duplicate-column = The column { $column } appears twice in the header row
fly-import-encoding = Row { $line } is not UTF-8 text; save the file as UTF-8 CSV
fly-import-malformed = Row { $line } is not valid CSV; check its quotes

## Built-in data failures: Resource access checks and the SeaORM service

fly-error-created-out-of-scope = The new record is outside the scope you can manage; check the fields that decide its owner and submit again
fly-error-updated-out-of-scope = The updated record is outside the scope you can manage; check the fields that decide its owner and save again
fly-error-record-object = The submitted form is incomplete; reload the page and fill in the form again
fly-error-record-id = This record link is not valid; go back to the list and select the record again
fly-error-search-unavailable = Search is not available for this list; use the filters instead
fly-error-column-unavailable = Column is not available for this query; clear the sort or filter on this column
fly-error-filter-value = Invalid filter value; change or clear the filter
fly-error-field-type = A field is filled in with the wrong format; check the form and submit again
fly-error-cursor-value = This page link is no longer valid; go back to the first page
fly-error-cursor-size = This page link is too long to open; go back to the first page
fly-error-cursor-query = The filters or sorting changed, so this page link no longer applies; go back to the first page
fly-error-owner-not-found = Parent record not found; it may have been deleted, so reload and try again
fly-error-related-not-found = Related record not found; it may have been deleted, so reload and select again
fly-error-relation-not-found = Relation not found; it may have been removed, so reload and try again
fly-error-pivot-ambiguous = This relation has duplicate data; ask an operator to clean it up
fly-error-pivot-mismatch = This relation already exists with different details; reload and edit the existing relation
fly-error-owned-elsewhere = This record is already under another parent record; remove it from that parent first
fly-error-relation-scope = The selected record is not available to this record; choose a record under the same tenant or parent
fly-error-relation-primary-key = The ID of a related record cannot be changed; undo the change to the ID
fly-error-relation-not-nullable = This record must stay under a parent record and cannot just be removed from it; delete the record to remove it
fly-error-relation-owner-fixed = This record's parent is decided by the tenant or parent it is under; it cannot be removed or moved to another parent
fly-error-save-conflict = The save conflicted with another change; reload, make your changes again and save
fly-error-save-unconfirmed = The save could not be confirmed; check the list before deciding to try again
fly-error-data-conflict = The operation conflicts with existing data; reload, check for duplicate or changed values and try again
fly-error-version-conflict = This record was changed or deleted by someone else after you opened it. Your input is still in the form; copy it, reload the page and save again
fly-error-database-failed = The operation did not complete and nothing was changed; try again later
fly-error-operation-unconfirmed = The operation may have taken effect; check the result before deciding to try again
fly-error-operation-failed = The operation failed; try again later

## Account

fly-account-invalid-credentials = Invalid credentials
fly-account-denied = Your current sign-in cannot perform this account action; sign in again
fly-account-signed-out = Your sign-in has ended; the account may have been deleted or disabled, or signed out elsewhere. Sign in again
fly-account-challenge-invalid = The sign-in verification has expired or the account has changed; sign in again
fly-account-not-found = The account does not exist; it may have been deleted
fly-account-not-member = The account is not a member of this tenant
fly-account-last-manager = The tenant must keep at least one manager; nothing was changed
fly-account-csrf-rejected = This page has expired; reload it and submit again
fly-account-conflict = Account has changed; reload and retry
fly-account-username-taken = Username is already taken
fly-account-password-rejected = The new password must have at least 12 characters; choose a longer one
fly-account-invalid-name = A name cannot be empty and can have at most 80 characters; remove line breaks, tabs and other characters that cannot be displayed
fly-account-rate-limited = Too many attempts; try again later
fly-account-unavailable = Account service unavailable
fly-account-referenced = Other records still reference this account; delete them first
fly-account-wrong-database = The operation could not be completed because of a system configuration problem; contact an operator

## Account pages

fly-account-sign-in = Sign in
fly-account-username = Username
fly-account-password = Password
fly-account-remember = Remember me
fly-account-register = Create account
fly-account-register-link = Create an account
fly-account-register-password-mismatch = The passwords do not match
fly-account-register-password-rejected = The password must have at least 12 characters; choose a longer one
fly-account-repeat-password = Confirm password
fly-account-sign-in-link = Already have an account? Sign in
fly-account-verify-title = Verify your identity
fly-account-verify = Verify
fly-account-continue-signing-in = Continue signing in
fly-account-code-or-recovery = Authentication or recovery code
fly-account-code = Authentication code
fly-account-title = Account
fly-account-profile = Profile
fly-account-display-name = Display name
fly-account-save-profile = Save profile
fly-account-profile-saved = Profile saved
fly-account-password-changed = Password changed. Sign in with your new password.
fly-account-totp-enabled = Two-factor authentication enabled. Sign in again with a code from your authenticator.
fly-account-totp-disabled = Two-factor authentication disabled. Sign in again with your password.
fly-account-signed-out-by-you = You have signed out.
fly-account-change-password = Change password
fly-account-current-password = Current password
fly-account-new-password = New password
fly-account-confirm-password = Confirm new password
fly-account-password-mismatch = The passwords do not match
fly-account-two-factor = Two-factor authentication
fly-account-totp-start = Set up two-factor authentication
fly-account-totp-enable = Enable two-factor authentication
fly-account-totp-disable = Disable two-factor authentication
fly-account-totp-instructions = Add this secret to your authenticator app, then save the recovery codes before enabling two-factor authentication.
fly-account-recovery-codes = Recovery codes
fly-account-totp-confirm = I saved my recovery codes; enable two-factor authentication
fly-account-current-tenant = Current tenant: { $tenant }
fly-account-switch-tenant = Switch to { $tenant }
fly-account-switch-tenant-title = Switch tenant
fly-account-impersonate-title = Act as another user
fly-account-impersonate = Act as { $user }
fly-account-impersonate-hint = Until you stop, pages show and change what { $user } can see. Changes are recorded under your own account.
fly-account-stop-impersonating-title = Stop acting as this user
fly-account-stop-impersonating = Return to your account
fly-panel-impersonating = You are acting as { $user }. Changes are recorded under your own account.
fly-account-tenants = Tenants
fly-account-all-tenants = View all tenants
fly-account-search-tenants = Search tenants
fly-account-tenant-name-or-id = Tenant name or ID
fly-account-tenants-capped = Only the first { $count } tenants are listed. Search to find the others.
fly-account-no-tenant-match = No tenant matches this search.
fly-account-clear-search = Clear search
fly-account-session = Session
fly-account-sign-out = Sign out
fly-account-back-to-panel = Back to panel
fly-account-field-required = This field is required
fly-account-field-too-long = This value is too long
fly-account-request-failed = The account action did not complete
fly-account-form-too-large = The submitted form is larger than the server accepts; shorten what you entered and submit again
fly-account-form-rejected = The submitted form cannot be processed; reload the page and fill it in again
fly-account-sign-in-again = Sign in again
fly-account-reload = Reload the page
fly-account-return = Return to your account
fly-account-go-back = Return to the previous page and try again

## Built-in users and members pages

fly-users-label = User
fly-users-plural-label = Users
fly-users-username = Username
fly-users-you = { $name } (you)
fly-users-username-hint = Used to sign in; stored in lowercase
fly-users-display-name = Display name
fly-users-display-name-hint = Shown in the panel; leave it empty to show the username
fly-users-password = Password
fly-users-new-password = New password
fly-users-password-hint = Tell the user through a separate channel; they can change it on their own account page
fly-users-status = Status
fly-users-active = Active
fly-users-disabled = Disabled
fly-users-two-factor = Two-factor
fly-users-two-factor-on = On
fly-users-two-factor-off = Off
fly-users-search = Search by the start of a username
fly-users-disable = Disable
fly-users-disable-heading = Disable this user?
fly-users-disable-description = The user can no longer sign in. Pages they have open in any tenant sign out at their next click or reload. Memberships and data stay.
fly-users-enable = Enable
fly-users-enable-heading = Enable this user?
fly-users-enable-description = The user can sign in again. Sign-ins from before it was disabled stay ended.
fly-users-reset-password = Reset password
fly-users-reset-password-heading = Set a new password
fly-users-reset-password-description = The user's old password is not needed. Pages they have open sign out at their next click or reload.
fly-users-reset-two-factor = Reset two-factor
fly-users-reset-two-factor-heading = Clear two-factor authentication for this user?
fly-users-reset-two-factor-description = For a user who lost both the authenticator and the recovery codes. They then sign in with the password alone and can turn two-factor on again on their own account page; pages they have open sign out at their next click or reload.
fly-users-delete = Delete
fly-users-delete-heading = Delete this user?
fly-users-delete-description = The user is deleted with their memberships in every tenant and their two-factor settings; this cannot be undone. They are signed out at once and the username can be used again. Nothing is deleted while business records still reference the user.
fly-users-disable-done = User disabled
fly-users-enable-done = User enabled
fly-users-reset-password-done = Password reset
fly-users-reset-two-factor-done = Two-factor reset
fly-users-delete-done = User deleted
fly-users-impersonate = Act as this user
fly-users-provision-done = Tenant set up
fly-users-current-password = Your password
fly-users-current-password-hint = This changes another user; enter your own sign-in password to confirm
fly-users-current-password-wrong = The password is incorrect
fly-users-provision = Set up tenant
fly-users-provision-heading = Set up a new tenant
fly-users-provision-description = Creates the tenant and makes an existing user its first manager, who then adds people on the members page.
fly-users-tenant-id = Tenant ID
fly-users-tenant-id-hint = Appears in panel addresses; no slashes, cannot be changed later
fly-users-tenant-name = Tenant name
fly-users-tenant-name-hint = Shown in the top bar and the tenant switcher
fly-users-first-manager = First manager
fly-users-first-manager-hint = The username of an existing user
fly-users-tenant-exists = This tenant ID is already in use; members of an existing tenant are managed by its own managers on the members page
fly-members-label = Member
fly-members-plural-label = Members
fly-members-role = Role
fly-members-role-placeholder = Not selected
fly-members-role-hint = The role decides what this member can do in the tenant; it cannot be higher than your own
fly-members-username-hint = The username of an existing user; people who are not users yet ask an operator to create them
fly-members-change-role = Change role
fly-members-change-role-heading = Change the role of this member
fly-members-change-role-description = The new role applies at the member's next action.
fly-members-remove = Remove
fly-members-remove-heading = Remove this member from the tenant?
fly-members-remove-description = Pages they have open in this tenant sign out at their next click or reload. The user and their other tenants stay.
fly-members-change-role-done = Role changed
fly-members-remove-done = Member removed
fly-members-unknown-user = No user has this username
fly-members-already-member = This user is already a member of the tenant; change their role instead
fly-members-role-unknown = Choose a role from the list
fly-members-role-above-yours = You cannot grant a role higher than your own

## Built-in queues and dead letters pages

fly-queues-label = Queue
fly-queues-plural-label = Queues
fly-queues-empty = No queues
fly-queues-empty-description = Task queues the application declares or configures appear here with their backlog and can be paused or resumed.
fly-queues-name = Queue
fly-queues-status = Status
fly-queues-active = Active
fly-queues-paused = Paused
fly-queues-paused-until = Resumes at
fly-queues-until-resumed = When resumed
fly-queues-scheduled = Scheduled
fly-queues-queued = Queued
fly-queues-running = Running
fly-queues-waiting = Waiting for children
fly-queues-unfinished = Unfinished
fly-queues-pause = Pause
fly-queues-pause-heading = Pause this queue?
fly-queues-pause-description = Every process stops claiming this queue's Tasks within one storage poll interval; Tasks already running finish. The queue stays paused until you resume it.
fly-queues-resume = Resume
fly-queues-pause-done = Queue paused
fly-queues-resume-done = Queue resumed
fly-dead-letters-label = Dead letter
fly-dead-letters-plural-label = Dead letters
fly-dead-letters-empty = No dead letters
fly-dead-letters-empty-description = Tasks that use up their retries appear here and can be replayed or purged.
fly-dead-letters-id = Task ID
fly-dead-letters-name = Task
fly-dead-letters-failed-at = Failed at
fly-dead-letters-failure-code = Error code
fly-dead-letters-failure = Last error
fly-dead-letters-failure-unknown = Not available
fly-dead-letters-replay = Replay
fly-dead-letters-replay-heading = Replay this dead letter?
fly-dead-letters-replay-description = The Task is submitted again with its original input, starting from the first attempt, and the dead letter is removed.
fly-dead-letters-replay-selected-heading = Replay these dead letters?
fly-dead-letters-replay-selected-description = Each Task is submitted again with its original input, starting from the first attempt, and its dead letter is removed. Ones already replayed or purged elsewhere are skipped.
fly-dead-letters-purge = Purge
fly-dead-letters-purge-heading = Purge this dead letter?
fly-dead-letters-purge-description = Purged dead letters cannot be recovered or replayed.
fly-dead-letters-purge-selected-heading = Purge these dead letters?
fly-dead-letters-replay-done = Dead letter replayed
fly-dead-letters-replay-selected-done = Selected dead letters replayed
fly-dead-letters-purge-done = Dead letter purged
fly-dead-letters-purge-selected-done = Selected dead letters purged
fly-requests-label = Request
fly-requests-plural-label = Requests
fly-requests-empty = No requests yet
fly-requests-empty-description = Recent business requests handled by this process appear here with the SQL and logs they produced.
fly-requests-started-at = Received at
fly-requests-method = Method
fly-requests-route = Route
fly-requests-status = Status
fly-requests-elapsed = Duration (ms)
fly-requests-statement-count = SQL statements
fly-requests-statement-elapsed = SQL time (ms)
fly-requests-request-id = Request ID
fly-requests-statements = SQL statements
fly-requests-statements-none = No SQL statements
fly-requests-sql = Statement
fly-requests-failures = Failed
fly-requests-logs = Warnings and errors
fly-requests-logs-none = No warnings or errors
fly-requests-level = Level
fly-requests-target = Source
fly-requests-message = Message
fly-requests-logs-omitted = Further warnings not kept

## Personal API tokens

fly-api-tokens-impersonation-forbidden = Personal API tokens cannot be issued while acting as another user
fly-api-tokens-invalid-name = Token name must be 1 to 64 characters without control or invisible characters
fly-api-tokens-invalid-abilities = Select at least one ability from the allowed catalog without duplicates
fly-api-tokens-invalid-expiry = Token expiration is outside the allowed range
fly-api-tokens-not-found = The API token does not exist or has already been revoked
fly-api-tokens-signed-out = Your sign-in has ended; sign in again to manage API tokens
fly-api-tokens-denied = Your current sign-in cannot manage personal API tokens
fly-api-tokens-limit-reached = Active session and token limit reached; revoke an unused token first
fly-api-tokens-unavailable = API token service unavailable; try again later
fly-api-tokens-title = API tokens
fly-api-tokens-subheading = Create and revoke personal API tokens scoped to specific abilities for automated calls.
fly-api-tokens-create-heading = Create API token
fly-api-tokens-list-heading = Active API tokens
fly-api-tokens-name = Name
fly-api-tokens-abilities = Abilities
fly-api-tokens-expires-in = Expiration
fly-api-tokens-expiry-days = { $days } days
fly-api-tokens-create = Create token
fly-api-tokens-reveal-title = Copy your personal API token now
fly-api-tokens-reveal-warning = You will not be able to see this token again after leaving or refreshing this page.
fly-api-tokens-copy = Copy token
fly-api-tokens-dismiss = I have saved it
fly-api-tokens-issued = API token created
fly-api-tokens-revoked = API token revoked
fly-api-tokens-created-at = Created
fly-api-tokens-last-used-at = Last used
fly-api-tokens-expires-at = Expires
fly-api-tokens-actions = Actions
fly-api-tokens-never-used = Never
fly-api-tokens-empty = No active API tokens
fly-api-tokens-empty-description = Personal API tokens you create appear here until they expire or are revoked.
fly-api-tokens-revoke = Revoke
fly-api-tokens-revoke-confirm = Revoke this token?
fly-api-tokens-revoke-confirm-action = Confirm revoke
fly-api-tokens-manage = Manage API tokens
fly-api-tokens-profile-note = Create scoped personal API tokens for MCP clients and automated integrations.
fly-api-tokens-back-to-account = Back to account
