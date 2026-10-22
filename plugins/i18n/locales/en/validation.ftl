validation-length-min = { $min ->
    [one] { $field } must be at least { NUMBER($min, useGrouping: "false") } character
   *[other] { $field } must be at least { NUMBER($min, useGrouping: "false") } characters
}
validation-length-max = { $max ->
    [one] { $field } must be at most { NUMBER($max, useGrouping: "false") } character
   *[other] { $field } must be at most { NUMBER($max, useGrouping: "false") } characters
}
validation-range-min = { $field } must be at least { $min }
validation-range-max = { $field } must be at most { $max }
validation-pattern = { $field } has an invalid format
validation-contains = { $field } must contain { $pattern }
validation-prefix = { $field } must start with { $pattern }
validation-suffix = { $field } must end with { $pattern }
validation-email = { $field } is not a valid email address
validation-url = { $field } is not a valid URL
validation-credit-card = { $field } is not a valid card number
validation-phone-number = { $field } is not a valid phone number
validation-ip = { $field } is not a valid { $kind } address
validation-matches = { $field } must match { $other }
validation-ascii = { $field } may only contain ASCII characters
validation-alphanumeric = { $field } may only contain letters and digits
validation-required = { $field } is required
validation-file-type = { $field } has file type { $mime }, allowed types are { $allowed }
