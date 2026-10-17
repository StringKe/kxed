## Orders resource

order-label = Order
order-plural-label = Orders
order-reference = Reference
order-title = Title
order-amount = Amount
order-created-by = Created by
order-tenant-total = Orders in tenant

## Form hints; the limits match the rules in orders/form.rs

order-reference-hint = Required; up to 40 letters, digits, dashes (-) or underscores (_)
order-title-hint = Required; up to 120 characters
order-amount-hint = Required; a whole number from 0 to 1000000

## Service failures

order-reference-invalid = Use up to 40 letters, digits, dashes or underscores for the reference
order-title-invalid = Enter a title of up to 120 characters
order-amount-invalid = Enter a whole amount from 0 to 1000000
order-not-found = Order not found; it may have been deleted, so go back to the list
order-tenant-required = Choose a tenant you belong to on the account page
order-creator-only = Only the creator or a tenant admin can change this order
order-reference-taken = This reference is already used; enter a different reference
order-reference-changed = The reference changed at the same time; reload and save again

## Top bar

order-brand = Order admin
order-tools-account = Account and tenants
order-tools-sign-out = Sign out
order-tools-tenant = Tenant: { $tenant }

## Admin home

order-home-hint = Open Orders in the sidebar to view and create the orders of this tenant.
