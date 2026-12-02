## पेज कार्रवाइयाँ

fly-create = बनाएं
fly-save = सहेजें
fly-cancel = रद्द करें
fly-edit = संपादित करें
fly-view = देखें
fly-delete = हटाएं
fly-more = अधिक
fly-try-again = फिर से प्रयास करें
fly-back-to = { $resource } पर वापस
fly-back-up = एक स्तर ऊपर
fly-back-home = मुख्य पेज पर वापस
fly-page-not-found = पेज नहीं मिला
fly-page-not-found-description = लिंक पुराना हो सकता है, या पता गलत लिखा गया हो।
fly-clear-filters = फ़िल्टर हटाएं
fly-create-heading = नया { $resource }
fly-edit-title = { $resource } संपादित करें
fly-edit-heading = { $record } संपादित करें
fly-view-heading = { $resource } का विवरण
fly-delete-confirm = यह { $resource_inline } हटाएं?
fly-delete-irreversible = इसे पूर्ववत नहीं किया जा सकता।
fly-delete-recoverable = इसे ट्रैश से बहाल किया जा सकता है।
fly-trash-open = ट्रैश
fly-trash-heading = हटाए गए { $resource }
fly-restore = बहाल करें
fly-restore-selected = चुने गए बहाल करें
fly-form-limit = यह सबमिशन सर्वर द्वारा एक अनुरोध में स्वीकार की जाने वाली सीमा से बड़ा है। आपका इनपुट अभी भी पेज पर है। एक बार में कम बदलाव सबमिट करें, उदाहरण के लिए विवरण पंक्तियाँ कई चरणों में जोड़ें।

## सूचनाएं

fly-created = { $resource } बनाया गया
fly-saved = { $resource } सहेजा गया
fly-saved-reload-failed = बदलाव सहेजे गए, लेकिन अपडेट किया गया रिकॉर्ड लोड नहीं हो सका। दोबारा सहेजने से पहले रीलोड करें।
fly-reload-record = रिकॉर्ड रीलोड करें
fly-deleted = { $resource } हटाया गया
fly-restored = { $count ->
    [one] { $resource } बहाल किया गया
   *[other] { $count } रिकॉर्ड बहाल किए गए
}
fly-bulk-restore-stopped = रिकॉर्ड { $id } पर बहाली रुकी। { $restored } बहाल हुए। { $unattempted } रिकॉर्ड बहाल करने की कोशिश नहीं की गई। { $error }
fly-bulk-action-stopped = रिकॉर्ड { $id } पर कार्रवाई रुकी। { $succeeded } सफल रहे। { $unattempted } की कोशिश नहीं की गई। { $error }
fly-bulk-action-rolled-back-at = रिकॉर्ड { $id } पर कार्रवाई रोलबैक हुई। कोई रिकॉर्ड नहीं बदला गया। { $error }
fly-bulk-action-rolled-back = कार्रवाई रोलबैक हुई। कोई रिकॉर्ड नहीं बदला गया। { $error }
fly-bulk-action-partial = { $succeeded } सफल, { $failed } विफल ({ $details })।
fly-bulk-action-partial-stopped = { $succeeded } सफल, { $failed } विफल ({ $details }), { $unattempted } की कोशिश नहीं की गई।
fly-bulk-action-interrupted = { $succeeded } सफल, { $unattempted } की कोशिश नहीं की गई।
fly-bulk-reselect = रिकॉर्ड दोबारा चुनें और फिर कोशिश करें।
fly-action-completed = कार्रवाई पूरी हुई
fly-action-denied = आपके पास इस सुविधा का उपयोग करने की अनुमति नहीं है; पहुँच के लिए अपने व्यवस्थापक से संपर्क करें
fly-operation-denied = आपके पास इन रिकॉर्ड को देखने या बदलने की अनुमति नहीं है; पहुँच के लिए अपने व्यवस्थापक से संपर्क करें
fly-operation-not-implemented = यह कार्रवाई अभी उपलब्ध नहीं है

## पेज की स्थितियाँ: खाली, अनुमति नहीं, अमान्य और विफल अलग रखी जाती हैं

fly-list-empty-title = अभी यहाँ कुछ नहीं है
fly-list-empty-description = नए रिकॉर्ड जोड़े जाने पर यहाँ दिखेंगे।
fly-list-empty-readonly-description = रिकॉर्ड होने पर यहाँ दिखेंगे।
fly-list-no-match = कोई मेल खाता रिकॉर्ड नहीं
fly-list-no-match-description = अधिक परिणाम देखने के लिए फ़िल्टर बदलें या हटाएं।
fly-trash-empty = ट्रैश खाली है
fly-trash-empty-description = हटाए गए रिकॉर्ड यहाँ दिखते हैं और बहाल किए जा सकते हैं।
fly-record-not-found = रिकॉर्ड नहीं मिला
fly-record-id-missing = लिंक यह नहीं बताता कि कौन सा रिकॉर्ड खोलना है; सूची पर वापस जाएं और एक चुनें
fly-access-denied = पहुँच अस्वीकृत
fly-invalid-request-title = अमान्य अनुरोध
fly-invalid-request = यह लिंक या सबमिशन संसाधित नहीं किया जा सकता; वापस जाएं और फिर से प्रयास करें
fly-load-failed = लोड नहीं हो सका
fly-dashboard-timeout = लोड होने का समय समाप्त
fly-panel-denied = इस पैनल तक पहुँच अस्वीकृत
fly-search-label = रिकॉर्ड खोजें
fly-search-placeholder = रिकॉर्ड खोजें
fly-search-placeholder-scope = { $scope } खोजें
fly-search-nothing = कोई मेल खाता रिकॉर्ड नहीं। आप यहाँ खोज सकते हैं: { $scope }
fly-search-scope-separator = {", "}
fly-search-failed = यहाँ खोज नहीं हो सकी। बाद में फिर से प्रयास करें
fly-search-incomplete = कुछ परिणाम गायब हो सकते हैं
fly-search-incomplete-detail = कुछ सूचियों तक पहुँच की पुष्टि नहीं हो सकी। बाद में फिर से प्रयास करें
fly-notifications-title = सूचनाएं
fly-notifications-unread = { $count ->
    [one] सूचनाएं, { $count } अपठित
   *[other] सूचनाएं, { $count } अपठित
}
fly-notifications-unread-badge = अपठित
fly-notifications-read = पढ़ा हुआ चिह्नित करें
fly-notifications-read-all = सभी को पढ़ा हुआ चिह्नित करें
fly-notifications-open = देखें
fly-notifications-more = और लोड करें
fly-notifications-empty = कोई सूचना नहीं
fly-notifications-empty-detail = आपके लिए नई सूचनाएं यहाँ दिखेंगी
fly-notifications-failed = सूचनाएं लोड नहीं हो सकीं। फिर से प्रयास करें
fly-notifications-update-failed = सूचनाएं अपडेट नहीं हो सकीं। फिर से प्रयास करें

## निर्यात और आयात

fly-export = निर्यात करें
fly-import = आयात करें
fly-export-too-many = निर्यात 10,000 पंक्तियों तक सीमित है; फ़िल्टर सीमित करें और फिर से निर्यात करें
fly-transfer-failed = निर्यात या आयात पूरा नहीं हुआ
fly-transfer-back = सूची पर वापस
fly-import-heading = { $resource } आयात करें
fly-import-help = एक UTF-8 CSV फ़ाइल अपलोड करें जिसकी पहली पंक्ति में स्तंभों के नाम हों: { $fields }। अधिकतम { $rows } पंक्तियाँ और 2 MiB। हर पंक्ति अलग से बनाई जाती है, इसलिए विफल पंक्ति बाकी को नहीं रोकती।
fly-import-file = CSV फ़ाइल
fly-import-submit = आयात करें
fly-import-again = दूसरी फ़ाइल आयात करें
fly-import-created = { $count ->
    [one] { $count } { $resource } आयात किया गया
   *[other] { $count } रिकॉर्ड आयात किए गए
}
fly-import-failed-rows = { $count ->
    [one] { $count } पंक्ति आयात नहीं हुई
   *[other] { $count } पंक्तियाँ आयात नहीं हुईं
}
fly-import-row-failed = पंक्ति { $line }: { $message }
fly-import-stopped = सेवा उपलब्ध न होने के कारण आयात पंक्ति { $line } पर रुक गया; उसके बाद की पंक्तियाँ आज़माई नहीं गईं। उन्हें बाद में फिर से आयात करें।
fly-import-ignored-columns = ये स्तंभ फ़ॉर्म फ़ील्ड नहीं हैं और छोड़ दिए गए: { $columns }
fly-import-row-width = इस पंक्ति में स्तंभों की संख्या शीर्षक पंक्ति से भिन्न है
fly-import-field-error = { $field }: { $message }
fly-import-no-columns = कोई स्तंभ किसी फ़ॉर्म फ़ील्ड से मेल नहीं खाता; स्तंभों के नाम फ़ील्ड के अनुसार रखें: { $fields }
fly-import-too-large = फ़ाइल 2 MiB से बड़ी है; इसे छोटी फ़ाइलों में बाँटें
fly-import-upload-too-large = अपलोड सर्वर द्वारा स्वीकार की जाने वाली सीमा से बड़ा है; फ़ाइल को छोटी फ़ाइलों में बाँटें
fly-import-too-many-rows = फ़ाइल में { $rows } से अधिक पंक्तियाँ हैं; इसे छोटी फ़ाइलों में बाँटें
fly-import-no-header = फ़ाइल खाली है; पहली पंक्ति में स्तंभों के नाम होने चाहिए
fly-import-blank-column = शीर्षक पंक्ति में एक स्तंभ का नाम नहीं है
fly-import-duplicate-column = शीर्षक पंक्ति में स्तंभ { $column } दो बार आता है
fly-import-encoding = पंक्ति { $line } UTF-8 टेक्स्ट नहीं है; फ़ाइल को UTF-8 CSV के रूप में सहेजें
fly-import-malformed = पंक्ति { $line } मान्य CSV नहीं है; इसके उद्धरण चिह्न जाँचें

## अंतर्निहित डेटा विफलताएँ: Resource पहुँच जाँच और SeaORM सेवा

fly-error-created-out-of-scope = नया रिकॉर्ड उस दायरे से बाहर है जिसे आप प्रबंधित कर सकते हैं; उसका स्वामी तय करने वाले फ़ील्ड जाँचें और फिर से सबमिट करें
fly-error-updated-out-of-scope = अपडेट किया गया रिकॉर्ड उस दायरे से बाहर है जिसे आप प्रबंधित कर सकते हैं; उसका स्वामी तय करने वाले फ़ील्ड जाँचें और फिर से सहेजें
fly-error-record-object = सबमिट किया गया फ़ॉर्म अधूरा है; पेज फिर से लोड करें और फ़ॉर्म दोबारा भरें
fly-error-record-id = इस रिकॉर्ड का लिंक मान्य नहीं है; सूची पर वापस जाएं और रिकॉर्ड फिर से चुनें
fly-error-search-unavailable = इस सूची के लिए खोज उपलब्ध नहीं है; इसके बजाय फ़िल्टर का उपयोग करें
fly-error-column-unavailable = इस क्वेरी के लिए स्तंभ उपलब्ध नहीं है; इस स्तंभ पर क्रम या फ़िल्टर हटाएं
fly-error-filter-value = अमान्य फ़िल्टर मान; फ़िल्टर बदलें या हटाएं
fly-error-field-type = कोई फ़ील्ड गलत प्रारूप में भरा गया है; फ़ॉर्म जाँचें और फिर से सबमिट करें
fly-error-cursor-value = यह पेज लिंक अब मान्य नहीं है; पहले पेज पर वापस जाएं
fly-error-cursor-size = यह पेज लिंक खोलने के लिए बहुत लंबा है; पहले पेज पर वापस जाएं
fly-error-cursor-query = फ़िल्टर या क्रम बदल गए, इसलिए यह पेज लिंक अब लागू नहीं होता; पहले पेज पर वापस जाएं
fly-error-owner-not-found = मूल रिकॉर्ड नहीं मिला; हो सकता है यह हटा दिया गया हो, इसलिए फिर से लोड करें और प्रयास करें
fly-error-related-not-found = संबंधित रिकॉर्ड नहीं मिला; हो सकता है यह हटा दिया गया हो, इसलिए फिर से लोड करके चुनें
fly-error-relation-not-found = संबंध नहीं मिला; हो सकता है यह हटा दिया गया हो, इसलिए फिर से लोड करें और प्रयास करें
fly-error-pivot-ambiguous = इस संबंध में डुप्लिकेट डेटा है; किसी ऑपरेटर से इसे साफ़ करने को कहें
fly-error-pivot-mismatch = यह संबंध पहले से अलग विवरण के साथ मौजूद है; फिर से लोड करें और मौजूदा संबंध संपादित करें
fly-error-owned-elsewhere = यह रिकॉर्ड पहले से किसी दूसरे मूल रिकॉर्ड के अंतर्गत है; पहले इसे उस मूल रिकॉर्ड से हटाएं
fly-error-relation-scope = चुना गया रिकॉर्ड इस रिकॉर्ड के लिए उपलब्ध नहीं है; उसी टेनेंट या मूल रिकॉर्ड के अंतर्गत रिकॉर्ड चुनें
fly-error-relation-primary-key = संबंधित रिकॉर्ड की ID बदली नहीं जा सकती; ID में किया गया बदलाव पूर्ववत करें
fly-error-relation-not-nullable = यह रिकॉर्ड किसी मूल रिकॉर्ड के अंतर्गत ही रह सकता है और उससे केवल हटाया नहीं जा सकता; इसे हटाने के लिए रिकॉर्ड को हटाएं
fly-error-relation-owner-fixed = इस रिकॉर्ड का मूल रिकॉर्ड उसके टेनेंट या उसके मूल से तय होता है; इसे हटाया या किसी दूसरे मूल रिकॉर्ड के अंतर्गत नहीं ले जाया जा सकता
fly-error-save-conflict = सहेजते समय किसी दूसरे बदलाव से टकराव हुआ; फिर से लोड करें, अपने बदलाव दोबारा करें और सहेजें
fly-error-save-unconfirmed = सहेजा गया या नहीं, इसकी पुष्टि नहीं हो सकी; फिर से प्रयास करने से पहले सूची में जाँचें
fly-error-data-conflict = यह कार्रवाई मौजूदा डेटा से टकराती है; फिर से लोड करें, डुप्लिकेट या बदले हुए मान जाँचें और फिर से प्रयास करें
fly-error-version-conflict = आपके खोलने के बाद यह रिकॉर्ड किसी और ने बदला या हटा दिया। आपका इनपुट अभी भी फ़ॉर्म में है; इसे कॉपी करें, पेज फिर से लोड करें और फिर से सहेजें
fly-error-database-failed = कार्रवाई पूरी नहीं हुई और कुछ नहीं बदला; बाद में फिर से प्रयास करें
fly-error-operation-unconfirmed = यह कार्रवाई शायद लागू हो गई है; फिर से प्रयास करने से पहले परिणाम जाँचें
fly-error-operation-failed = कार्रवाई विफल रही; बाद में फिर से प्रयास करें

## खाता

fly-account-invalid-credentials = अमान्य क्रेडेंशियल
fly-account-denied = आपका मौजूदा साइन-इन यह खाता कार्रवाई नहीं कर सकता; फिर से साइन इन करें
fly-account-signed-out = आपका साइन-इन समाप्त हो गया है; खाता हटाया या निष्क्रिय किया गया हो सकता है, या कहीं और से साइन आउट किया गया हो। फिर से साइन इन करें
fly-account-challenge-invalid = साइन-इन सत्यापन की अवधि समाप्त हो गई या खाता बदल गया; फिर से साइन इन करें
fly-account-not-found = खाता मौजूद नहीं है; हो सकता है यह हटा दिया गया हो
fly-account-not-member = यह खाता इस टेनेंट का सदस्य नहीं है
fly-account-last-manager = टेनेंट में कम से कम एक प्रबंधक रहना चाहिए; कुछ नहीं बदला गया
fly-account-csrf-rejected = यह पेज समाप्त हो गया है; इसे फिर से लोड करें और फिर से सबमिट करें
fly-account-conflict = खाता बदल गया है; फिर से लोड करें और प्रयास करें
fly-account-username-taken = यह उपयोगकर्ता नाम पहले से लिया गया है
fly-account-password-rejected = नए पासवर्ड में कम से कम 12 अक्षर होने चाहिए; लंबा पासवर्ड चुनें
fly-account-invalid-name = नाम खाली नहीं हो सकता और अधिकतम 80 अक्षरों का हो सकता है; पंक्ति विराम, टैब और दिखाई न देने वाले अन्य अक्षर हटाएं
fly-account-rate-limited = बहुत अधिक प्रयास; बाद में फिर से प्रयास करें
fly-account-unavailable = खाता सेवा उपलब्ध नहीं है
fly-account-referenced = अन्य रिकॉर्ड अभी भी इस खाते का संदर्भ देते हैं; पहले उन्हें हटाएं
fly-account-wrong-database = सिस्टम कॉन्फ़िगरेशन समस्या के कारण कार्रवाई पूरी नहीं हो सकी; ऑपरेटर से संपर्क करें

## खाता पेज

fly-account-sign-in = साइन इन करें
fly-account-username = उपयोगकर्ता नाम
fly-account-password = पासवर्ड
fly-account-remember = मुझे याद रखें
fly-account-register = खाता बनाएं
fly-account-register-link = नया खाता बनाएं
fly-account-register-password-mismatch = पासवर्ड मेल नहीं खाते
fly-account-register-password-rejected = पासवर्ड में कम से कम 12 अक्षर होने चाहिए; लंबा पासवर्ड चुनें
fly-account-repeat-password = पासवर्ड की पुष्टि करें
fly-account-sign-in-link = पहले से खाता है? साइन इन करें
fly-account-verify-title = अपनी पहचान सत्यापित करें
fly-account-verify = सत्यापित करें
fly-account-continue-signing-in = साइन इन जारी रखें
fly-account-code-or-recovery = प्रमाणीकरण या रिकवरी कोड
fly-account-code = प्रमाणीकरण कोड
fly-account-title = खाता
fly-account-profile = प्रोफ़ाइल
fly-account-display-name = प्रदर्शित नाम
fly-account-save-profile = प्रोफ़ाइल सहेजें
fly-account-profile-saved = प्रोफ़ाइल सहेजी गई
fly-account-password-changed = पासवर्ड बदल गया। अपने नए पासवर्ड से साइन इन करें।
fly-account-totp-enabled = दो-चरणीय प्रमाणीकरण सक्षम हो गया। अपने ऑथेंटिकेटर ऐप के कोड से फिर से साइन इन करें।
fly-account-totp-disabled = दो-चरणीय प्रमाणीकरण बंद हो गया। अपने पासवर्ड से फिर से साइन इन करें।
fly-account-signed-out-by-you = आप साइन आउट हो गए हैं।
fly-account-change-password = पासवर्ड बदलें
fly-account-current-password = मौजूदा पासवर्ड
fly-account-new-password = नया पासवर्ड
fly-account-confirm-password = नए पासवर्ड की पुष्टि करें
fly-account-password-mismatch = पासवर्ड मेल नहीं खाते
fly-account-two-factor = दो-चरणीय प्रमाणीकरण
fly-account-totp-start = दो-चरणीय प्रमाणीकरण सेट करें
fly-account-totp-enable = दो-चरणीय प्रमाणीकरण सक्षम करें
fly-account-totp-disable = दो-चरणीय प्रमाणीकरण बंद करें
fly-account-totp-instructions = इस गुप्त कुंजी को अपने ऑथेंटिकेटर ऐप में जोड़ें, फिर दो-चरणीय प्रमाणीकरण सक्षम करने से पहले रिकवरी कोड सहेजें।
fly-account-recovery-codes = रिकवरी कोड
fly-account-totp-confirm = मैंने अपने रिकवरी कोड सहेज लिए हैं; दो-चरणीय प्रमाणीकरण सक्षम करें
fly-account-current-tenant = मौजूदा टेनेंट: { $tenant }
fly-account-switch-tenant = { $tenant } पर स्विच करें
fly-account-switch-tenant-title = टेनेंट बदलें
fly-account-impersonate-title = किसी दूसरे उपयोगकर्ता के रूप में कार्य करें
fly-account-impersonate = { $user } के रूप में कार्य करें
fly-account-impersonate-hint = जब तक आप रोकते नहीं, पेज वही दिखते और बदलते हैं जो { $user } देख सकते हैं। बदलाव आपके अपने खाते के अंतर्गत दर्ज होते हैं।
fly-account-stop-impersonating-title = इस उपयोगकर्ता के रूप में कार्य करना बंद करें
fly-account-stop-impersonating = अपने खाते पर वापस जाएं
fly-panel-impersonating = आप { $user } के रूप में कार्य कर रहे हैं। बदलाव आपके अपने खाते के अंतर्गत दर्ज होते हैं।
fly-account-tenants = टेनेंट
fly-account-all-tenants = सभी टेनेंट देखें
fly-account-search-tenants = टेनेंट खोजें
fly-account-tenant-name-or-id = टेनेंट का नाम या ID
fly-account-tenants-capped = केवल पहले { $count } टेनेंट सूचीबद्ध हैं। बाकी खोजने के लिए खोजें।
fly-account-no-tenant-match = इस खोज से कोई टेनेंट नहीं मिला।
fly-account-clear-search = खोज हटाएं
fly-account-session = सत्र
fly-account-sign-out = साइन आउट करें
fly-account-back-to-panel = पैनल पर वापस
fly-account-field-required = यह फ़ील्ड आवश्यक है
fly-account-field-too-long = यह मान बहुत लंबा है
fly-account-request-failed = खाता कार्रवाई पूरी नहीं हुई
fly-account-form-too-large = सबमिट किया गया फ़ॉर्म सर्वर द्वारा स्वीकार की जाने वाली सीमा से बड़ा है; जो दर्ज किया है उसे छोटा करें और फिर से सबमिट करें
fly-account-form-rejected = सबमिट किया गया फ़ॉर्म संसाधित नहीं किया जा सकता; पेज फिर से लोड करें और इसे दोबारा भरें
fly-account-sign-in-again = फिर से साइन इन करें
fly-account-reload = पेज फिर से लोड करें
fly-account-return = अपने खाते पर वापस जाएं
fly-account-go-back = पिछले पेज पर वापस जाएं और फिर से प्रयास करें

## अंतर्निहित उपयोगकर्ता और सदस्य पेज

fly-users-label = उपयोगकर्ता
fly-users-plural-label = उपयोगकर्ता
fly-users-username = उपयोगकर्ता नाम
fly-users-you = { $name } (आप)
fly-users-username-hint = साइन इन के लिए उपयोग होता है; छोटे अक्षरों में सहेजा जाता है
fly-users-display-name = प्रदर्शित नाम
fly-users-display-name-hint = पैनल में दिखाया जाता है; उपयोगकर्ता नाम दिखाने के लिए इसे खाली छोड़ें
fly-users-password = पासवर्ड
fly-users-new-password = नया पासवर्ड
fly-users-password-hint = उपयोगकर्ता को किसी दूसरे चैनल से बताएं; वे इसे अपने खाता पेज पर बदल सकते हैं
fly-users-status = स्थिति
fly-users-active = सक्रिय
fly-users-disabled = निष्क्रिय
fly-users-two-factor = दो-चरणीय
fly-users-two-factor-on = चालू
fly-users-two-factor-off = बंद
fly-users-search = उपयोगकर्ता नाम की शुरुआत से खोजें
fly-users-disable = निष्क्रिय करें
fly-users-disable-heading = इस उपयोगकर्ता को निष्क्रिय करें?
fly-users-disable-description = यह उपयोगकर्ता अब साइन इन नहीं कर सकता। किसी भी टेनेंट में उनके खुले पेज अगली क्लिक या रीलोड पर साइन आउट हो जाते हैं। सदस्यताएं और डेटा बने रहते हैं।
fly-users-enable = सक्रिय करें
fly-users-enable-heading = इस उपयोगकर्ता को सक्रिय करें?
fly-users-enable-description = यह उपयोगकर्ता फिर से साइन इन कर सकता है। निष्क्रिय किए जाने से पहले के साइन-इन समाप्त ही रहते हैं।
fly-users-reset-password = पासवर्ड रीसेट करें
fly-users-reset-password-heading = नया पासवर्ड सेट करें
fly-users-reset-password-description = उपयोगकर्ता के पुराने पासवर्ड की आवश्यकता नहीं है। उनके खुले पेज अगली क्लिक या रीलोड पर साइन आउट हो जाते हैं।
fly-users-reset-two-factor = दो-चरणीय प्रमाणीकरण रीसेट करें
fly-users-reset-two-factor-heading = इस उपयोगकर्ता का दो-चरणीय प्रमाणीकरण हटाएं?
fly-users-reset-two-factor-description = उस उपयोगकर्ता के लिए जिसने ऑथेंटिकेटर और रिकवरी कोड दोनों खो दिए। इसके बाद वे केवल पासवर्ड से साइन इन करते हैं और अपने खाता पेज पर दो-चरणीय प्रमाणीकरण फिर से चालू कर सकते हैं; उनके खुले पेज अगली क्लिक या रीलोड पर साइन आउट हो जाते हैं।
fly-users-delete = हटाएं
fly-users-delete-heading = इस उपयोगकर्ता को हटाएं?
fly-users-delete-description = यह उपयोगकर्ता हर टेनेंट में अपनी सदस्यताओं और दो-चरणीय सेटिंग्स के साथ हटा दिया जाता है; इसे पूर्ववत नहीं किया जा सकता। वे तुरंत साइन आउट हो जाते हैं और उपयोगकर्ता नाम फिर से उपयोग किया जा सकता है। जब तक व्यावसायिक रिकॉर्ड इस उपयोगकर्ता का संदर्भ देते हैं, तब तक कुछ नहीं हटाया जाता।
fly-users-disable-done = उपयोगकर्ता निष्क्रिय किया गया
fly-users-enable-done = उपयोगकर्ता सक्रिय किया गया
fly-users-reset-password-done = पासवर्ड रीसेट हुआ
fly-users-reset-two-factor-done = दो-चरणीय प्रमाणीकरण रीसेट हुआ
fly-users-delete-done = उपयोगकर्ता हटाया गया
fly-users-impersonate = इस उपयोगकर्ता के रूप में कार्य करें
fly-users-provision-done = टेनेंट सेट अप हुआ
fly-users-current-password = आपका पासवर्ड
fly-users-current-password-hint = यह किसी दूसरे उपयोगकर्ता को बदलता है; पुष्टि के लिए अपना साइन-इन पासवर्ड दर्ज करें
fly-users-current-password-wrong = पासवर्ड गलत है
fly-users-provision = टेनेंट सेट अप करें
fly-users-provision-heading = नया टेनेंट सेट अप करें
fly-users-provision-description = टेनेंट बनाता है और किसी मौजूदा उपयोगकर्ता को उसका पहला प्रबंधक बनाता है, जो फिर सदस्य पेज पर लोगों को जोड़ता है।
fly-users-tenant-id = टेनेंट ID
fly-users-tenant-id-hint = पैनल पतों में दिखता है; इसमें स्लैश नहीं हो सकता और बाद में इसे बदला नहीं जा सकता
fly-users-tenant-name = टेनेंट का नाम
fly-users-tenant-name-hint = शीर्ष बार और टेनेंट स्विचर में दिखाया जाता है
fly-users-first-manager = पहला प्रबंधक
fly-users-first-manager-hint = किसी मौजूदा उपयोगकर्ता का उपयोगकर्ता नाम
fly-users-tenant-exists = यह टेनेंट ID पहले से उपयोग में है; मौजूदा टेनेंट के सदस्यों को उसके अपने प्रबंधक सदस्य पेज पर प्रबंधित करते हैं
fly-members-label = सदस्य
fly-members-plural-label = सदस्य
fly-members-role = भूमिका
fly-members-role-placeholder = चयनित नहीं
fly-members-role-hint = भूमिका तय करती है कि यह सदस्य टेनेंट में क्या कर सकता है; यह आपकी अपनी भूमिका से ऊँची नहीं हो सकती
fly-members-username-hint = किसी मौजूदा उपयोगकर्ता का उपयोगकर्ता नाम; जो लोग अभी उपयोगकर्ता नहीं हैं, वे ऑपरेटर से उन्हें बनाने को कहें
fly-members-change-role = भूमिका बदलें
fly-members-change-role-heading = इस सदस्य की भूमिका बदलें
fly-members-change-role-description = नई भूमिका सदस्य की अगली कार्रवाई पर लागू होती है।
fly-members-remove = निकालें
fly-members-remove-heading = इस सदस्य को टेनेंट से निकालें?
fly-members-remove-description = इस टेनेंट में उनके खुले पेज अगली क्लिक या रीलोड पर साइन आउट हो जाते हैं। उपयोगकर्ता और उनके अन्य टेनेंट बने रहते हैं।
fly-members-change-role-done = भूमिका बदल गई
fly-members-remove-done = सदस्य निकाल दिया गया
fly-members-unknown-user = इस उपयोगकर्ता नाम वाला कोई उपयोगकर्ता नहीं है
fly-members-already-member = यह उपयोगकर्ता पहले से टेनेंट का सदस्य है; इसके बजाय उसकी भूमिका बदलें
fly-members-role-unknown = सूची से कोई भूमिका चुनें
fly-members-role-above-yours = आप अपनी भूमिका से ऊँची भूमिका नहीं दे सकते

## अंतर्निहित कतार और डेड लेटर पेज

fly-queues-label = कतार
fly-queues-plural-label = कतारें
fly-queues-empty = कोई कतार नहीं
fly-queues-empty-description = एप्लिकेशन द्वारा घोषित या कॉन्फ़िगर की गई कार्य कतारें अपने बैकलॉग के साथ यहाँ दिखती हैं और उन्हें रोका या फिर से शुरू किया जा सकता है।
fly-queues-name = कतार
fly-queues-status = स्थिति
fly-queues-active = सक्रिय
fly-queues-paused = रुका हुआ
fly-queues-paused-until = फिर शुरू होने का समय
fly-queues-until-resumed = फिर से शुरू होने पर
fly-queues-scheduled = निर्धारित
fly-queues-queued = कतार में
fly-queues-running = चल रहा है
fly-queues-waiting = चाइल्ड कार्यों की प्रतीक्षा में
fly-queues-unfinished = अधूरा
fly-queues-pause = रोकें
fly-queues-pause-heading = इस कतार को रोकें?
fly-queues-pause-description = हर प्रक्रिया एक स्टोरेज पोल अंतराल के भीतर इस कतार के Task लेना बंद कर देती है; पहले से चल रहे Task पूरे होते हैं। जब तक आप इसे फिर से शुरू नहीं करते, कतार रुकी रहती है।
fly-queues-resume = फिर से शुरू करें
fly-queues-pause-done = कतार रोक दी गई
fly-queues-resume-done = कतार फिर से शुरू हुई
fly-dead-letters-label = डेड लेटर
fly-dead-letters-plural-label = डेड लेटर
fly-dead-letters-empty = कोई डेड लेटर नहीं
fly-dead-letters-empty-description = जिन Task के सभी पुनः प्रयास समाप्त हो गए हैं वे यहाँ दिखते हैं और उन्हें फिर से चलाया या मिटाया जा सकता है।
fly-dead-letters-id = Task ID
fly-dead-letters-name = Task
fly-dead-letters-failed-at = विफल होने का समय
fly-dead-letters-failure-code = त्रुटि कोड
fly-dead-letters-failure = अंतिम त्रुटि
fly-dead-letters-failure-unknown = उपलब्ध नहीं
fly-dead-letters-replay = फिर से चलाएं
fly-dead-letters-replay-heading = इस डेड लेटर को फिर से चलाएं?
fly-dead-letters-replay-description = Task को उसके मूल इनपुट के साथ पहले प्रयास से दोबारा सबमिट किया जाता है और डेड लेटर हटा दिया जाता है।
fly-dead-letters-replay-selected-heading = इन डेड लेटर को फिर से चलाएं?
fly-dead-letters-replay-selected-description = हर Task को उसके मूल इनपुट के साथ पहले प्रयास से दोबारा सबमिट किया जाता है और उसका डेड लेटर हटा दिया जाता है। जो पहले ही कहीं और फिर से चलाए या मिटाए गए हैं, उन्हें छोड़ दिया जाता है।
fly-dead-letters-purge = मिटाएं
fly-dead-letters-purge-heading = इस डेड लेटर को मिटाएं?
fly-dead-letters-purge-description = मिटाए गए डेड लेटर बहाल या फिर से नहीं चलाए जा सकते।
fly-dead-letters-purge-selected-heading = इन डेड लेटर को मिटाएं?
fly-dead-letters-replay-done = डेड लेटर फिर से चलाया गया
fly-dead-letters-replay-selected-done = चुने गए डेड लेटर फिर से चलाए गए
fly-dead-letters-purge-done = डेड लेटर मिटा दिया गया
fly-dead-letters-purge-selected-done = चुने गए डेड लेटर मिटा दिए गए
fly-requests-label = अनुरोध
fly-requests-plural-label = अनुरोध
fly-requests-empty = अभी कोई अनुरोध नहीं
fly-requests-empty-description = इस प्रक्रिया द्वारा संभाले गए हाल के व्यावसायिक अनुरोध उनके द्वारा उत्पन्न SQL और लॉग के साथ यहाँ दिखते हैं।
fly-requests-started-at = प्राप्त होने का समय
fly-requests-method = विधि
fly-requests-route = रूट
fly-requests-status = स्थिति
fly-requests-elapsed = अवधि (ms)
fly-requests-statement-count = SQL स्टेटमेंट
fly-requests-statement-elapsed = SQL समय (ms)
fly-requests-request-id = अनुरोध ID
fly-requests-statements = SQL स्टेटमेंट
fly-requests-statements-none = कोई SQL स्टेटमेंट नहीं
fly-requests-sql = स्टेटमेंट
fly-requests-failures = विफल
fly-requests-logs = चेतावनियाँ और त्रुटियाँ
fly-requests-logs-none = कोई चेतावनी या त्रुटि नहीं
fly-requests-level = स्तर
fly-requests-target = स्रोत
fly-requests-message = संदेश
fly-requests-logs-omitted = और चेतावनियाँ जो नहीं रखी गईं
