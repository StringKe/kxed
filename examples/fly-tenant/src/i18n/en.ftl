## Orders resource

order-label = Order
order-plural-label = Orders
order-reference = Reference
order-title = Title
order-amount = Amount
order-created-by = Created by
order-tenant-total = Orders in tenant
order-search-placeholder = Reference or title
order-delete-selected = Delete selected
order-deleted-selected-notice = Selected orders deleted

## Shipping board

order-board = Shipping
order-board-description = Live shipping queue for this tenant with instant updates across open boards
order-shipping = Shipping
order-shipped = Shipped
order-awaiting = Awaiting shipment
order-ship = Ship
order-shipped-notice = Order shipped
order-cancel-selected = Cancel selected
order-cancelled-notice = Selected orders cancelled

## Form hints; the limits match the rules in orders/form.rs

order-reference-hint = Required; up to 40 letters, digits, dashes (-) or underscores (_)
order-title-hint = Required; up to 120 characters
order-amount-hint = Required; a whole number from 0 to 1000000

## Service failures

order-amount-invalid = Enter a whole amount from 0 to 1000000
order-not-found = Order not found; it may have been deleted, so go back to the list
order-id-invalid = Order IDs in links start at 1; check the link or go back to the list
order-tenant-required = Orders are open to members of business tenants; switch to a business tenant you belong to on the account page
order-creator-only = Only the creator or a tenant admin can change this order
order-reference-taken = This reference is already used; enter a different reference
order-reference-changed = The reference changed at the same time; reload and save again

## Order lines under an order

order-line-label = Order line
order-line-plural-label = Order lines
order-line-item = Item
order-line-quantity = Quantity
order-line-quantity-hint = Required; a whole number from 1 to 10000
order-line-quantity-invalid = Enter a whole quantity from 1 to 10000
order-line-not-found = Order line not found; it may have been deleted, so go back to the list

## Brand and sidebar groups

order-brand = Order admin
ops-brand = Operations
nav-orders = Order management
nav-access = Members and accounts
nav-ops = System operations

## Tenant directory on the operations panel

tenant-label = Tenant
tenant-plural-label = Tenants
tenant-id = Tenant ID
tenant-name = Name

## Order settings page on the operations panel

order-settings = Order settings
order-settings-invoice-prefix = Invoice number prefix
order-settings-invoice-prefix-help = Printed before the number on invoices issued for orders
order-settings-payment-terms = Payment terms (days)
order-settings-payment-terms-help = Days a customer has to pay an invoice, 0 to 365
order-settings-late-fee = Late fee (%)
order-settings-late-fee-help = Charged on overdue invoices, 0 to 100; leave empty for none
order-settings-tax-included = Amounts include tax
order-settings-tax-included-help = Order amounts are entered with tax included

## Admin home

order-home = Overview
order-home-description = All orders in this tenant, read when the page opens or refreshes
order-home-refresh = Refresh
order-summary = Orders in this tenant
order-count = Orders
order-amount-total = Total amount
order-mine = Created by me
role-admin = Administrator
role-member = Member
role-operator = Operator

## Welcome notification written by db seed

welcome-title = Welcome to the order back office
welcome-body = Orders of your tenant are listed under Orders

## Frontend workbench page

workbench = Workbench
workbench-description = A frontend app embedded in the admin that calls procedures with your session
workbench-greeting = Signed in to the workbench
workbench-open-full = Open full screen
workbench-leave-full = Back to admin
