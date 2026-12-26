(() => {
  if (window !== top || !["https://rutube.ru","https://www.rutube.ru"].includes(location.origin)) return;

  const key=Symbol.for("GameCinema.rutubePromos");
  if (window[key]) return;
  // RUTUBE can replace the episode without replacing the document. Look only
  // at inserted controls, not at every timer tick or every image on the page.
  const action='button,a,[role="button"]';
  const ctaSelector=action+',[class*="__button" i],[class*="__cta" i]';
  const dialog='dialog[open],[role="dialog"],[aria-modal="true"],[class*="modal" i],[class*="popup" i]';
  const closeIcon='[aria-label^="Закрыть" i],[title^="Закрыть" i],[aria-label="Close" i],'+
    '[data-testid*="close" i],[class*="close" i],[class*="cross" i],use[href*="close" i]';
  const pending=new Set(), handled=new WeakSet();
  let frame=0;
  function check(watch) {
    if (!watch.isConnected || watch.textContent.trim()!=="Смотреть" ||
        !watch.checkVisibility({checkVisibilityCSS:true})) return;
    const cta=watch.getBoundingClientRect();
    if (cta.width<100 || cta.height<20) return;
    for (let card=watch.parentElement; card && card!==document.body; card=card.parentElement) {
      if (card.querySelector('form,input,textarea,select,iframe,video,[contenteditable=true]')) return;
      const icon=card.querySelector(closeIcon);
      if (!icon) continue;
      const close=icon.closest('button,[role=button]') || (icon instanceof SVGElement ? icon.closest('div,span') : icon);
      if (!(close instanceof HTMLElement) || !card.contains(close) ||
          close.closest('a,form,[disabled],[aria-disabled=true],[hidden],[inert]') ||
          handled.has(close) || !close.checkVisibility({checkVisibilityCSS:true})) return;
      const text=card.textContent.trim();
      if (text.length>700 || /подтверд|возраст|авториз|войти|регистрац|оплат|подписк|покупк|парол|согласие|18\s*\+/i.test(text)) return;
      if ([...card.querySelectorAll(action)].some(b=>b!==watch && b!==close &&
          !b.contains(watch) && b.textContent.trim() && b.clientWidth)) return;
      const x=close.getBoundingClientRect();
      if (x.width<8 || x.width>80 || x.height<8 || x.height>80 ||
          x.left<cta.left+cta.width/2 || x.bottom>cta.top) return;
      let floating=false;
      for (let e=card;e && e!==document.body;e=e.parentElement) {
        if (e.matches(dialog) || getComputedStyle(e).position==="fixed") {floating=true;break;}
      }
      if (!floating) return;
      const poster=[...card.querySelectorAll('img,picture,div,figure')].some(img=>
        img.clientWidth>=cta.width*0.65 && img.clientHeight>=80 &&
        (img.matches('img,picture') || getComputedStyle(img).backgroundImage.includes("url(")));
      if (!poster) return;
      handled.add(close);
      close.click();
      return;
    }
  }
  function queue(node) {
    if (node.textContent.trim()!=="Смотреть") return;
    node=node.closest(action) || node;
    pending.add(node);
    if (!frame) frame=requestAnimationFrame(()=>{
      frame=0;
      if (location.pathname.startsWith("/video/")) pending.forEach(check);
      pending.clear();
    });
  }
  const observer=new MutationObserver(records=>{
    if (!location.pathname.startsWith("/video/")) return;
    for (const record of records) for (const node of record.addedNodes) {
      if (node.nodeType===3 && node.data.trim()==="Смотреть") {
        const button=node.parentElement?.closest(ctaSelector);
        if (button) queue(button);
      }
      if (node.nodeType!==1) continue;
      if (node.matches(ctaSelector)) queue(node);
      if (node.childElementCount) node.querySelectorAll(ctaSelector).forEach(queue);
      if (node.matches(closeIcon)) node.closest(dialog)?.querySelectorAll(ctaSelector).forEach(queue);
    }
  });
  function loaded(e) {
    if (e.target instanceof HTMLImageElement && location.pathname.startsWith("/video/"))
      e.target.closest(dialog)?.querySelectorAll(ctaSelector).forEach(queue);
  }
  function stop() {
    observer.disconnect();
    document.removeEventListener("load",loaded,true);
    window.removeEventListener("pagehide",stop);
    if(frame) cancelAnimationFrame(frame);
    pending.clear();
    delete window[key];
  }
  window[key]=stop;
  window.addEventListener("pagehide",stop);
  document.addEventListener("load",loaded,true);
  observer.observe(document,{subtree:true,childList:true});
  if(location.pathname.startsWith("/video/")) document.querySelectorAll(dialog).forEach(
    box=>box.querySelectorAll(ctaSelector).forEach(queue));
})()
