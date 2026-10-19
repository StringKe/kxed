## Page actions

fly-create = Create
fly-save = Save
fly-cancel = Cancel
fly-edit = Edit
fly-delete = Delete
fly-more = More
fly-try-again = Try again
fly-back-to = Back to { $resource }
fly-back-up = Up one level
fly-clear-filters = Clear filters
fly-create-heading = New { $resource }
fly-edit-title = Edit { $resource }
fly-edit-heading = Edit { $record }
fly-view-heading = { $resource } details
fly-delete-confirm = Delete this { $resource }?
fly-delete-irreversible = This cannot be undone.
fly-form-limit = This submission is larger than the server accepts in one request. Your input is still on the page. Submit fewer changes at a time, for example by adding detail rows in several steps.

## Notifications

fly-created = { $resource } created
fly-saved = { $resource } saved
fly-deleted = { $resource } deleted
fly-action-completed = Action completed
fly-action-denied = You do not have permission to use this feature; ask your administrator for access
fly-operation-denied = You do not have permission to view or change these records; ask your administrator for access

## Page states: empty, denied, invalid and failed are kept apart

fly-list-empty-title = No { $resource } yet
fly-list-empty-description = { $resource } appear here once they are added.
fly-list-empty-readonly-description = { $resource } appear here when there are any.
fly-list-no-match = No matching { $resource }
fly-list-no-match-description = Change or clear the filters to see more results.
fly-record-not-found = Record not found
fly-record-id-missing = The link does not say which record to open; go back to the list and select one
fly-access-denied = Access denied
fly-invalid-request = This link or submission cannot be processed; go back and try again
fly-load-failed = Unable to load
fly-dashboard-timeout = Loading timed out
fly-panel-denied = Panel access denied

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
fly-error-owner-not-found = Owner record not found; it may have been deleted, so reload and try again
fly-error-related-not-found = Related record not found; it may have been deleted, so reload and select again
fly-error-relation-not-found = Relation not found; it may have been removed, so reload and try again
fly-error-pivot-ambiguous = This relation has duplicate data; ask an administrator to clean it up
fly-error-pivot-mismatch = This relation already exists with different details; reload and edit the existing relation
fly-error-owned-elsewhere = Record already belongs to another owner; detach it from that owner first
fly-error-relation-scope = Relation conflicts with record scope; choose a record in the same scope
fly-error-relation-primary-key = The ID of a related record cannot be changed; undo the change to the ID
fly-error-relation-not-nullable = This record must belong to an owner record and cannot just be detached; delete the record to remove it
fly-error-relation-owner-fixed = Relation ownership is fixed by record scope; the record cannot be detached or moved
fly-error-save-conflict = The save conflicted with another change; reload, make your changes again and save
fly-error-save-unconfirmed = The save could not be confirmed; check the list before deciding to try again
fly-error-data-conflict = The operation conflicts with existing data; reload, check for duplicate or changed values and try again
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
fly-account-csrf-rejected = This page has expired; reload it and submit again
fly-account-conflict = Account has changed; reload and retry
fly-account-username-taken = Username is already taken
fly-account-password-rejected = The new password must have at least 12 characters; choose a longer one
fly-account-invalid-name = A name cannot be empty and can have at most 80 characters; remove line breaks, tabs and other characters that cannot be displayed
fly-account-rate-limited = Too many attempts; try again later
fly-account-unavailable = Account service unavailable
fly-account-referenced = Other records still reference this account; delete them first
fly-account-wrong-database = The operation could not be completed because of a system configuration problem; contact your administrator

## Account pages

fly-account-sign-in = Sign in
fly-account-username = Username
fly-account-password = Password
fly-account-remember = Remember me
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
fly-account-totp-enabled = Authenticator enabled. Sign in again with a code from your authenticator.
fly-account-totp-disabled = Authenticator disabled. Sign in again with your password.
fly-account-signed-out-by-you = You have signed out.
fly-account-change-password = Change password
fly-account-current-password = Current password
fly-account-new-password = New password
fly-account-confirm-password = Confirm new password
fly-account-password-mismatch = The passwords do not match
fly-account-two-factor = Two-factor authentication
fly-account-totp-start = Set up authenticator
fly-account-totp-enable = Enable authenticator
fly-account-totp-disable = Disable authenticator
fly-account-totp-instructions = Add this secret to your authenticator, then save the recovery codes before enabling it.
fly-account-recovery-codes = Recovery codes
fly-account-totp-confirm = I saved my recovery codes; enable authenticator
fly-account-current-tenant = Current tenant: { $tenant }
fly-account-switch-tenant = Switch to { $tenant }
fly-account-switch-tenant-title = Switch tenant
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

## Built-in account and member pages

fly-accounts-label = Account
fly-accounts-plural-label = Accounts
fly-accounts-username = Username
fly-accounts-username-hint = Used to sign in; stored in lowercase
fly-accounts-display-name = Display name
fly-accounts-display-name-hint = Shown in the panel; leave it empty to show the username
fly-accounts-password = Password
fly-accounts-new-password = New password
fly-accounts-password-hint = Tell the user through a separate channel; they can change it on the account page
fly-accounts-status = Status
fly-accounts-active = Active
fly-accounts-disabled = Disabled
fly-accounts-two-factor = Two-factor
fly-accounts-two-factor-on = On
fly-accounts-two-factor-off = Off
fly-accounts-search = Search by the start of a username
fly-accounts-disable = Disable
fly-accounts-disable-heading = Disable this account?
fly-accounts-disable-description = The account can no longer sign in and its sessions end at their next check, in every tenant. Memberships and data stay.
fly-accounts-enable = Enable
fly-accounts-enable-heading = Let this account sign in again?
fly-accounts-enable-description = Sessions from before it was disabled stay ended.
fly-accounts-reset-password = Reset password
fly-accounts-reset-password-heading = Set a new password
fly-accounts-reset-password-description = The current password is not needed. The account's sessions end at their next check.
fly-members-label = Member
fly-members-plural-label = Members
fly-members-role = Role
fly-members-role-hint = The role decides what this member can do in the tenant
fly-members-username-hint = The account must already exist; create it on the accounts page or with fly user create
fly-members-change-role = Change role
fly-members-change-role-heading = Change the role of this member
fly-members-change-role-description = The new role applies at the member's next action.
fly-members-remove = Remove
fly-members-remove-heading = Remove this member from the tenant?
fly-members-remove-description = Their sessions in this tenant end at their next check. The account and its other tenants stay.
fly-members-unknown-user = No account has this username
fly-members-already-member = This account is already a member of the tenant; change its role instead
