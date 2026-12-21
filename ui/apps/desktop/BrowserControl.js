// Loaded only in a Chromium isolated world. The agent supplies data, never code.
({action, target, text}) => {
    const fail = error => ({error});
    // A Google verification page includes the visitor's IP and the full
    // continuation URL. Leave the challenge entirely in the user's pane.
    if (["www.google.com","google.com","www.google.co.th","google.co.th"].includes(location.hostname)
            && location.pathname.startsWith("/sorry/")) {
        globalThis.wajaControls?.clear();
        if (action !== "read") return fail("Human verification required. Wait for the user.");
        return {needsUser:true,controls:[],visibleText:"Google requires human verification. Ask the user to complete it in Waja. Stop here, then read after confirmation."};
    }
    const clean = s => (s || "").replace(/\s+/g, " ").trim().slice(0, 120);
    const sensitive = e => e.matches("input[type=password],input[type=file],input[type=hidden]") ||
        /password|passcode|one-time-code|cc-|otp|secret|credit.card|รหัสผ่าน/i.test(
            [e.autocomplete, e.name, e.id, e.placeholder, e.getAttribute("aria-label")].join(" "));
    const label = e => clean(e.getAttribute("aria-label") ||
        e.labels?.[0]?.innerText || e.placeholder || e.innerText || e.title || e.name || e.id);
    const visible = e => e.isConnected && e.getClientRects().length &&
        e.checkVisibility({opacityProperty:true,visibilityProperty:true}) && !e.closest("[inert]");
    const identity = e => [label(e), e.type, e.href, e.formAction, e.disabled].join("|");
    const highlight = e => e.animate([
        {outline:"3px solid #3984ff", outlineOffset:"3px"},
        {outline:"3px solid transparent", outlineOffset:"6px"}
    ], {duration:1500});
    if (action === "scroll") {
        window.scrollBy({top:Number(text),behavior:"smooth"});
        return {done:true};
    }
    if (action !== "read") {
        const item = globalThis.wajaControls?.get(target);
        if (!item || item.url !== location.href || !visible(item.node) ||
            identity(item.node) !== item.identity) return fail("Control changed. Read the new page.");
        const e = item.node;
        if (action === "click" && text && clean(text) !== label(e) &&
            !(e.matches("input[type=button],input[type=submit]") && clean(text) === clean(e.value)))
            return fail("Label does not match. Read again, verify the target and click by ID with empty text. Do not translate labels.");
        if (sensitive(e) || e.matches(":disabled,[aria-disabled=true]")) return fail("Protected or disabled field.");
        e.scrollIntoView({block:"center", inline:"nearest", behavior:"instant"});
        const r = e.getBoundingClientRect();
        if (!e.contains(document.elementFromPoint(r.left+r.width/2, r.top+r.height/2)))
            return fail("Control is covered. Read the current page.");
        highlight(e);
        if (action === "click") {
            if (e instanceof HTMLAnchorElement && !/^https?:$/.test(e.protocol)) return fail("Only HTTP(S) links.");
            e.click();
        } else {
            if (e.readOnly) return fail("Read-only field.");
            e.focus({preventScroll:true});
            if (action === "select" && e instanceof HTMLSelectElement) {
                const option = Array.from(e.options).find(o => !o.disabled && (o.label === text || o.value === text));
                if (!option) return fail("Unknown option.");
                e.value = option.value;
            } else if (action === "type" && (e instanceof HTMLTextAreaElement ||
                (e instanceof HTMLInputElement && /^(text|search|url|email|tel|number|date|time)$/.test(e.type)))) {
                e.value = text;
                if (e.value !== text) return fail("Field rejected this value.");
            } else if (action === "type" && e.isContentEditable) {
                e.textContent = text;
            } else return fail("Use type on a text field or select on a list.");
            e.dispatchEvent(new InputEvent("input",{bubbles:true, composed:true, inputType:"insertText", data:text}));
            e.dispatchEvent(new Event("change",{bubbles:true}));
        }
        return {done:true};
    }
    // Maintain IDs across viewport changes, but never reassign a removed
    // control's number to a different element on the same page.
    const ids = globalThis.wajaIds ??= new WeakMap();
    globalThis.wajaNextId ??= 1;
    const controls = [];
    const refs = new Map();
    globalThis.wajaControls = refs;
    const onScreen = e => {
        const r=e.getBoundingClientRect();
        return r.top<innerHeight && r.bottom>0 && r.left<innerWidth && r.right>0;
    };
    const candidates = document.querySelectorAll("a[href],button,input,textarea,select,summary,[contenteditable=true],[role=button],[role=link],[role=checkbox],[role=textbox],[role=tab]");
    let remaining = 6500;
    for (const e of candidates) {
        if (!visible(e) || sensitive(e) || !onScreen(e) || !(e instanceof HTMLElement)) continue;
        if (!ids.has(e)) ids.set(e, globalThis.wajaNextId++);
        const id=ids.get(e);
        const control = {id, role:e.getAttribute("role") || e.type || e.localName, label:label(e)};
        if (e.matches("input[type=submit],input[type=button]") && !control.label) control.label=clean(e.value);
        if (e.matches("input,textarea") && e.value && !e.matches("input[type=checkbox],input[type=radio]"))
            control.filled=true;
        if (e.matches(":disabled,[aria-disabled=true]")) control.disabled=true;
        if (e.matches("input[type=checkbox],input[type=radio]")) control.checked=e.checked;
        if (e instanceof HTMLSelectElement) {
            control.options = Array.from(e.options).slice(0,25).map(o=>clean(o.label));
            control.selected = clean(e.selectedOptions[0]?.label);
        }
        controls.push(control);
        refs.set(id,{node:e,identity:identity(e),url:location.href});
        remaining -= JSON.stringify(control).length;
        if (remaining<=0) break;
    }
    const walker=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT);
    let content="", inspected=0;
    const range=document.createRange();
    while (walker.nextNode() && content.length<6000 && ++inspected<30000) {
        const n=walker.currentNode, e=n.parentElement;
        if (!e || !n.textContent.trim() || e.closest("script,style,noscript,textarea,select,[contenteditable=true]") || !visible(e)) continue;
        range.selectNodeContents(n);
        if (onScreen(range)) content+=n.textContent.trim().slice(0,6000-content.length)+"\n";
    }
    return {page:(location.origin+location.pathname).slice(0,500),title:clean(document.title),
        scrollY:Math.round(scrollY),maxScroll:Math.max(0,document.documentElement.scrollHeight-innerHeight),
        visibleText:content,controls};
}
