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
fly-edit-heading = Edit { $record }
fly-view-heading = { $resource } details
fly-delete-confirm = Delete this { $resource }?
fly-delete-irreversible = This cannot be undone.
fly-leave-unsaved-title = You have unsaved changes
fly-leave-unsaved = If you leave this page, these changes will be lost.
fly-leave-stay = Stay on page
fly-leave-discard = Leave

## Notifications

fly-created = { $resource } created
fly-saved = { $resource } saved
fly-deleted = { $resource } deleted
fly-action-completed = Action completed
fly-action-denied = This action is not allowed
fly-operation-denied = This operation is not allowed

## Page states: empty, denied, invalid and failed are kept apart

fly-list-empty-title = No { $resource } yet
fly-list-empty-description = { $resource } appear here once they are added.
fly-list-no-match = No matching { $resource }
fly-list-no-match-description = Change or clear the filters to see more results.
fly-record-not-found = Record not found
fly-record-id-missing = Record id is missing
fly-access-denied = Access denied
fly-invalid-request = Invalid request
fly-load-failed = Unable to load
fly-panel-denied = Panel access denied

## Built-in data failures: Resource access checks and the SeaORM service

fly-error-created-out-of-scope = The new record is outside the allowed scope
fly-error-updated-out-of-scope = The updated record is outside the allowed scope
fly-error-record-object = Expected a record object
fly-error-record-id = Invalid record id
fly-error-search-unavailable = Search is not available
fly-error-column-unavailable = Column is not available for this query
fly-error-filter-value = Invalid filter value
fly-error-field-type = A field value has the wrong type
fly-error-cursor-value = Invalid cursor value
fly-error-cursor-size = Cursor exceeds the supported size
fly-error-cursor-query = Invalid cursor for this query
fly-error-owner-not-found = Owner record not found
fly-error-related-not-found = Related record not found
fly-error-relation-not-found = Relation not found
fly-error-pivot-ambiguous = Multiple pivot records match this relation
fly-error-pivot-mismatch = Relation already exists with different pivot values
fly-error-owned-elsewhere = Record already belongs to another owner
fly-error-relation-scope = Relation conflicts with record scope
fly-error-relation-primary-key = Relation cannot change a primary key
fly-error-relation-not-nullable = Relation foreign key is not nullable
fly-error-relation-owner-fixed = Relation ownership is fixed by record scope
fly-error-save-conflict = The save conflicted with another change. Try again.
fly-error-save-unconfirmed = The save could not be confirmed. Check the list before trying again.
fly-error-data-conflict = The operation conflicts with existing data
fly-error-database-failed = Database operation failed
fly-error-operation-unconfirmed = The operation may have taken effect. Check the result before trying again.
fly-error-operation-failed = The operation failed

## Account

fly-account-invalid-credentials = Invalid credentials
fly-account-denied = Account access denied
fly-account-conflict = Account has changed; reload and retry
fly-account-username-taken = Username is already taken
fly-account-password-rejected = Password does not meet the length requirement
fly-account-invalid-name = Name is empty, too long or contains control or invisible characters
fly-account-rate-limited = Too many attempts; try again later
fly-account-unavailable = Account service unavailable
fly-account-referenced = Other records still reference this account; delete them first
fly-account-wrong-database = The transaction is not on the database of the account table
