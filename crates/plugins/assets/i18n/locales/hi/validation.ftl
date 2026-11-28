validation-length-min = { $min ->
    [one] { $field } में कम से कम { NUMBER($min, useGrouping: "false") } वर्ण होना चाहिए
   *[other] { $field } में कम से कम { NUMBER($min, useGrouping: "false") } वर्ण होने चाहिए
}
validation-length-max = { $max ->
    [one] { $field } में अधिकतम { NUMBER($max, useGrouping: "false") } वर्ण हो सकता है
   *[other] { $field } में अधिकतम { NUMBER($max, useGrouping: "false") } वर्ण हो सकते हैं
}
validation-range-min = { $field } कम से कम { $min } होना चाहिए
validation-range-max = { $field } अधिकतम { $max } होना चाहिए
validation-pattern = { $field } का प्रारूप अमान्य है
validation-contains = { $field } में { $pattern } होना चाहिए
validation-prefix = { $field } { $pattern } से शुरू होना चाहिए
validation-suffix = { $field } { $pattern } पर समाप्त होना चाहिए
validation-email = { $field } मान्य ईमेल पता नहीं है
validation-url = { $field } मान्य URL नहीं है
validation-credit-card = { $field } मान्य कार्ड संख्या नहीं है
validation-phone-number = { $field } मान्य फ़ोन नंबर नहीं है
validation-ip = { $field } मान्य { $kind } पता नहीं है
validation-matches = { $field } { $other } से मेल खाना चाहिए
validation-ascii = { $field } में केवल ASCII वर्ण हो सकते हैं
validation-alphanumeric = { $field } में केवल अक्षर और अंक हो सकते हैं
validation-required = { $field } आवश्यक है
validation-file-type = { $field } की फ़ाइल प्रकार { $mime } है, अनुमत प्रकार { $allowed } हैं
