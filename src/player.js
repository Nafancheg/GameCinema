((adLevel = null) => {
  const name = Symbol.for("GameCinema.player");
  window[name]?.close?.();
  const mainPlayer = "#movie_player video.html5-main-video";
  const youtube = location.protocol==="https:" &&
    (location.hostname==="youtube.com" || location.hostname.endsWith(".youtube.com"));
  const rutube = location.protocol==="https:" &&
    (location.hostname==="rutube.ru" || location.hostname.endsWith(".rutube.ru"));
  const vk = location.protocol==="https:" && /(^|\.)(vkvideo\.ru|vk\.com)$/.test(location.hostname);
  const supportsCC=youtube || rutube || vk;
  // VK's document contains recommendation previews. The actual player owns
  // an open shadow tree with its own media events and stylesheet scope.
  function vkRoots() {
    return [...document.querySelectorAll("vk-video-player, vk-video-player *")]
      .map(e=>e.shadowRoot).filter(Boolean);
  }
  const vkAds='.ads-container,[data-testid="ad-container"]';
  function vkContent(v) {
    return v.getRootNode().querySelector('video.player-media,[data-testid="video-container"] video');
  }
  function vkSpot(v) {
    return vk && v.getRootNode() instanceof ShadowRoot && v.closest(vkAds);
  }
  function adPlayer(v) {
    if (vkSpot(v)) {
      // The ad element remains in the player between spots, sometimes with
      // the previous clip still loaded. Never treat a hidden slot as a spot.
      if (v.ended || !v.videoWidth || v.closest('.ads-container.hidden,[hidden],[aria-hidden=true]')) return null;
      return v.getRootNode();
    }
    if (rutube && v.matches('video.raichu-adver-tag, #native-advert_container video')) {
      return v.closest('[data-testid="advert"]');
    }
    if (!youtube) return null;
    return v.closest("#movie_player.ad-showing, #movie_player.ad-interrupting");
  }
  // During an ad change the old button can remain in the DOM. Only consider
  // explicit skip controls. Never click a subscription, CTA or surrounding ad.
  // VK uses a disabled button on compact layouts and a div with a separate
  // readiness class on desktop. A countdown uses the same test id.
  const skipSelector=vk ? 'button[data-testid="ad-skip-button"]:enabled,div[data-testid="ad-skip-button"].skippable'
    : rutube
    ? 'button[data-testid="advert-skip"][aria-label="Пропустить рекламу"]'
    : ":is(button,[role=button]):is(.ytp-skip-ad-button,.ytp-ad-skip-button-modern,.ytp-ad-skip-button)";
  function skipButtons(player) {
    if (!player) return [];
    return [...player.querySelectorAll(skipSelector)].reverse().filter(button=>{
      if (vk) {
        const label=(button.ariaLabel || button.textContent).trim().replace(/\s+/g," ");
        if (!/^(пропустить( рекламу)?|skip( ads?)?)$/i.test(label)) return false;
        if (button.closest('.rb-adman-cta-btn,.rb-adman-cta-block,.disabled') ||
            button.querySelector('a[href]')) return false;
      }
      if (button.matches(":disabled") ||
          button.closest('[hidden],[inert],[aria-disabled="true"],[aria-hidden="true"],a[href]')) return false;
      if (!button.checkVisibility({checkOpacity:true,checkVisibilityCSS:true})) return false;
      const r=button.getBoundingClientRect();
      return r.width>0 && r.height>0 && r.right>0 && r.bottom>0 && r.left<innerWidth &&
        r.top<innerHeight && getComputedStyle(button).pointerEvents!=="none";
    });
  }

  let watched, adRoot, frame=0, retryAt=0, lastButton, attempts=0;
  let lastTime=0, source="", slot="", unavailableSince=null;
  const adState=new MutationObserver(checkAd);
  const adControls=new MutationObserver(scheduleSkip);
  // Keep the user's setting for the entire ad break, not per creative.
  let sound=null, resumeTimer=0;
  function applyLevel(v) {
    const level=sound.volume*adLevel;
    if (Math.abs(v.volume-level)>0.00001) v.volume=level;
    if (v.muted!==sound.muted) v.muted=sound.muted;
  }
  function quietAd() {
    if (adLevel === null) return;
    if (resumeTimer) {clearTimeout(resumeTimer);resumeTimer=0;}
    if (!sound) {
      // VK and RUTUBE use a separate ad element, sometimes at full volume.
      const content=vk ? vkContent(video) : rutube ? video.closest('[data-testid="layout-loader"],section.video-player')
        ?.querySelector('video[data-testid="video"]') : null;
      const settings=content || video;
      sound={muted:settings.muted,volume:settings.volume,players:new Map(),content};
    }
    if (!sound.players.has(video)) {
      sound.players.set(video,{muted:video.muted,volume:video.volume});
      video.addEventListener("volumechange",keepQuiet);
    }
    applyLevel(video);
  }
  function keepQuiet(e) {
    // The site can reset volume while loading another ad into the same node.
    const v=e.currentTarget;
    if (sound && adPlayer(v)) applyLevel(v);
  }
  function restoreSound() {
    clearTimeout(resumeTimer);
    resumeTimer=0;
    if (!sound) return;
    const saved=sound;
    sound=null;
    if (saved.content) saved.players.set(saved.content,saved);
    if (video && !saved.players.has(video)) saved.players.set(video,saved);
    for (const [v,original] of saved.players) {
      v.removeEventListener("volumechange",keepQuiet);
      const desired=v===video && !saved.content ? saved : original;
      if (v.volume!==desired.volume) v.volume=desired.volume;
      if (v.muted!==desired.muted) v.muted=desired.muted;
    }
  }
  function updateSound(active) {
    if (active) quietAd();
    else if (sound && !resumeTimer) {
      // YouTube can briefly drop both ad classes between consecutive spots.
      resumeTimer=setTimeout(()=>{
        resumeTimer=0;
        if (video?.isConnected && adPlayer(video)) quietAd();
        else restoreSound();
      },120);
    }
  }
  // Keep language and timing in the site player. Mirror only plain text.
  let cue, captionSource, captionToggle, captionTrack;
  const captions=new MutationObserver(renderCue);
  function ruTrack() {
    // RUTUBE leaves the track hidden even when its own renderer is enabled.
    // An ad can share the player controls but has a separate video element.
    return [...video.textTracks].find(t=>t.mode==="hidden" &&
      (t.kind==="captions" || t.kind==="subtitles"));
  }
  function ccButton() {
    if (!video?.isConnected || adPlayer(video)) return null;
    let b;
    if (youtube) b=video.closest("#movie_player")?.querySelector("button.ytp-subtitles-button");
    else if (vk) b=video.getRootNode().querySelector('button[data-testid="subtitles-btn"]');
    else if (rutube && ruTrack()) {
      b=video.closest('[data-testid="layout-loader"],section.video-player')?.querySelector(
        'button[data-testid="onSubtitleButton"],button[data-testid="offSubtitleButton"]');
    }
    if (!b || b.disabled || b.hidden || b.getAttribute("aria-disabled")==="true" ||
        getComputedStyle(b).display==="none") return null;
    return b;
  }
  function ccEnabled(button) {
    if (vk) return !!button && (button.getAttribute("aria-pressed")==="true" ||
      !!button.querySelector(".subtitles-icon") || /^(выключить субтитры|turn off (subtitles|captions))/i.test(button.ariaLabel));
    return rutube ? button?.dataset.testid==="offSubtitleButton"
      : button?.getAttribute("aria-pressed")==="true";
  }
  function renderCue() {
    const enabled=captionToggle?.isConnected && ccEnabled(captionToggle) &&
      video?.matches(":popover-open") && !adPlayer(video);
    let text="";
    if (enabled && captionTrack) {
      text=Array.from(captionTrack.activeCues || [],c=>c.getCueAsHTML?.().textContent.trim())
        .filter(Boolean).join("\n");
    } else if (enabled && captionSource?.isConnected) {
      const lines=captionSource.querySelectorAll(vk ? ".caption-line" : ".caption-visual-line");
      text=[...(lines.length || vk ? lines : captionSource.querySelectorAll(".ytp-caption-segment"))]
        .filter(n=>!n.closest(".ytp-caption-window-top")?.querySelector("svg"))
        .map(n=>n.textContent.trim()).filter(Boolean).join("\n");
    }
    if (!text) {
      cue?.remove();
      cue=null;
      return;
    }
    if (!cue) {
      cue=document.createElement("div");
      cue.setAttribute("data-gamecinema-cc","");
      cue.setAttribute("popover","manual");
      cue.setAttribute("dir","auto");
      cue.setAttribute("aria-hidden","true");
      document.documentElement.append(cue);
    }
    if (cue.textContent!==text) cue.textContent=text;
    if (!cue.matches(":popover-open")) cue.showPopover();
  }
  function stopCaptions() {
    captions.disconnect();
    captionTrack?.removeEventListener("cuechange",renderCue);
    captionTrack=captionSource=captionToggle=null;
  }
  function trackCaptions() {
    const button=ccButton();
    const track=rutube && button ? ruTrack() : null;
    const source=vk ? button?.getRootNode().querySelector('[data-testid="subtitles-container"]')
      : youtube ? button?.closest("#movie_player")?.querySelector(".ytp-caption-window-container") : null;
    if (button===captionToggle && source===captionSource && track===captionTrack) return;
    stopCaptions();
    captionToggle=button;
    captionSource=source;
    captionTrack=track;
    if (track) track.addEventListener("cuechange",renderCue);
    if (button) captions.observe(button,{attributeFilter:[rutube ? "data-testid" : vk ? "aria-label" : "aria-pressed"]});
    if (source) captions.observe(source,{subtree:true,childList:true,characterData:true});
    renderCue();
  }
  let exposed=null;
  function lowerButton() {
    if (!exposed) return;
    const b=exposed;
    exposed=null;
    if (b.matches(":popover-open")) b.hidePopover();
    b.removeAttribute("popover");
    b.removeAttribute("data-gamecinema-skip");
  }
  function raiseButton(b) {
    if (exposed===b && b.matches(":popover-open")) return;
    lowerButton();
    if (b.hasAttribute("popover")) return;
    exposed=b;
    b.setAttribute("data-gamecinema-skip","");
    b.setAttribute("popover","manual");
    try {b.showPopover();} catch {lowerButton();}
  }
  function resetSkip() {
    lowerButton();
    retryAt=0;
    lastButton=null;
    unavailableSince=null;
    attempts=0;
  }
  function newClip() {
    resetSkip();
    lastTime=video.currentTime;
    source=video.currentSrc;
    slot="";
    scheduleSkip();
  }
  function checkClip() {
    // A pod can reuse the same media element, URL and button. Watch the
    // timeline and the ad counter too, without treating a countdown as a new ad.
    let now="";
    const counters=vk ? '.rb-adman-ad-actions .remain-time,[data-testid="ad-counter"]'
      : rutube ? '[data-testid="advert-current-time"]'
      : ".ytp-ad-simple-ad-badge,.ytp-ad-position-text,.ytp-ad-position";
    for (const counter of adRoot.querySelectorAll(counters)) {
      const m=counter.textContent.match(/\b(\d{1,2})\s*(?:\/|из|з|of|von|de)\s*(\d{1,2})\b/i);
      if (m) {now=m[1]+"/"+m[2];break;}
    }
    if (source!==video.currentSrc || video.currentTime+0.75<lastTime ||
        (now && slot && now!==slot)) newClip();
    if (now) slot=now;
    lastTime=video.currentTime;
  }
  function skipPoint(manual) {
    if (!video?.isConnected || !video.matches(":popover-open")) return;
    if (vk && !vkSpot(video)) return;
    checkAd();
    if (!adRoot) return;
    checkClip();
    const buttons=skipButtons(adRoot);
    if (!buttons.length) {
      lowerButton();
      unavailableSince??=performance.now();
      return;
    }
    // Some breaks have only a new countdown and no media change event.
    if (unavailableSince!==null && performance.now()-unavailableSince>400) resetSkip();
    unavailableSince=null;
    if (!manual && (performance.now()<retryAt || attempts>=3)) return;
    const button=buttons.find(b=>b!==lastButton) || buttons[0];
    raiseButton(button);
    if (!button.matches(":popover-open")) return;
    const r=button.getBoundingClientRect();
    const x=Math.floor(r.left+r.width/2),y=Math.floor(r.top+r.height/2);
    const target=button.getRootNode().elementFromPoint(x,y);
    if (!target || !button.contains(target) || target.closest("a[href]")) return;
    attempts++;
    lastButton=button;
    retryAt=performance.now()+(attempts===1 ? 650 : 1400);
    return [x,y];
  }
  function scheduleSkip() {
    if (!adRoot || frame) return;
    frame=requestAnimationFrame(()=>{
      frame=0;
      if (!video?.isConnected || !adRoot) return;
      checkClip();
      if (exposed && !skipButtons(adRoot).includes(exposed)) lowerButton();
    });
  }
  function checkAd() {
    if ((!youtube && !rutube && !vk) || !video?.isConnected) return;
    const root=youtube ? video.closest("#movie_player") : vk ? video.closest(".ads-container") : null;
    if (watched!==root) {
      adState.disconnect();
      watched=root;
      if (root) adState.observe(root,{attributeFilter:["class","hidden","aria-hidden"]});
    }
    const active=adPlayer(video);
    updateSound(active);
    trackCaptions();
    if (active!==adRoot) {
      adControls.disconnect();
      adRoot=active;
      newClip();
      if (active) adControls.observe(active,{subtree:true,childList:true,characterData:true,
        attributeFilter:["hidden","disabled","aria-disabled","aria-hidden","inert","class"]});
    }
    scheduleSkip();
  }
  function stopAds() {
    adState.disconnect();
    adControls.disconnect();
    resetSkip();
    if (frame) cancelAnimationFrame(frame);
    frame=0;
    watched=adRoot=null;
  }
  const score = v => {
    const {width, height} = v.getBoundingClientRect();
    const main = (v.matches(mainPlayer) || adPlayer(v)) && width && height;
    return (main ? 2e9 : 0) + (v.paused ? 0 : 1e9) + width * height;
  };
  const roots=vk ? vkRoots() : [];
  const playable=v=>v.readyState>=1 && v.videoWidth && !v.hasAttribute("popover") &&
    (!vkSpot(v) || !!adPlayer(v));
  const initial = (roots.length ? roots : [document]).flatMap(r=>[...r.querySelectorAll("video")])
    .filter(playable)
    .sort((a,b) => score(b) - score(a))[0];
  if (!initial?.showPopover) return 0;

  // A responsive player rewrites its inline width, height and offset on resize.
  // Keep the viewport rules separate so the page can maintain its own layout.
  const marker = "data-gamecinema-video";
  const selector = "video["+marker+"]";
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(`
    html, body { scrollbar-width:none !important; }
    html::-webkit-scrollbar, body::-webkit-scrollbar { display:none !important; }
    /* Cover the page between the removal of one player and the next playing event. */
    html::after {
      content:"" !important; position:fixed !important; inset:0 !important;
      background:black !important; z-index:2147483647 !important; pointer-events:none !important;
    }
    ${selector}:popover-open {
      position:fixed !important; inset:0 !important;
      width:100vw !important; height:100vh !important;
      min-width:0 !important; min-height:0 !important;
      max-width:none !important; max-height:none !important;
      margin:0 !important; padding:0 !important; border:0 !important;
      border-radius:0 !important; background:black !important;
      transform:none !important; translate:none !important; scale:none !important;
      object-fit:contain !important; object-position:center !important;
      display:block !important; visibility:visible !important; opacity:1 !important;
      clip-path:none !important; transition:none !important; animation:none !important;
    }
    ${selector}::backdrop { background:black !important; }
    ${selector}::-webkit-media-controls { display:none !important; }
    [data-gamecinema-skip]:popover-open {
      position:fixed !important; inset:auto 12px 12px auto !important;
      margin:0 !important; transform:none !important;
    }
    [data-gamecinema-skip]::backdrop { background:transparent !important; pointer-events:none !important; }
    [data-gamecinema-cc]:popover-open {
      position:fixed !important; inset:auto 0 5vh !important; margin:0 auto !important;
      box-sizing:border-box !important; width:fit-content !important; max-width:94vw !important;
      padding:0.14em 0.38em !important; border:0 !important; border-radius:0.28em !important;
      font:600 clamp(12px,min(3.2vw,6vh),40px)/1.22 "Segoe UI",sans-serif !important;
      white-space:pre-line !important; overflow-wrap:anywhere !important; text-align:center !important;
      color:white !important; background:rgba(0,0,0,.76) !important; pointer-events:none !important;
    }
    [data-gamecinema-cc]::backdrop { background:transparent !important; pointer-events:none !important; }
  `);
  document.adoptedStyleSheets.push(sheet);
  let video, lastVolume=0.5;
  let eventRoot=null, rebindTimer=0;
  function bind(root) {
    eventRoot?.removeEventListener("playing",playing,true);
    if (eventRoot && eventRoot!==document) {
      const i=eventRoot.adoptedStyleSheets.indexOf(sheet);
      if (i>=0) eventRoot.adoptedStyleSheets.splice(i,1);
    }
    eventRoot=root;
    if (!root) return;
    if (root!==document) root.adoptedStyleSheets.push(sheet);
    root.addEventListener("playing",playing,true);
  }
  // A new episode can replace the entire VK player. During a replacement
  // wait for the new host without ever promoting a preview from the feed.
  function rebind(retries=8) {
    rebindTimer=0;
    if (video.isConnected) return;
    const root=vkRoots().find(r=>r.host.clientWidth);
    if (!root) {
      if (retries) rebindTimer=setTimeout(()=>rebind(retries-1),400);
      return;
    }
    if (root!==eventRoot) bind(root);
    const next=[...root.querySelectorAll("video")].filter(playable)
      .sort((a,b)=>score(b)-score(a))[0];
    if (next) show(next);
  }
  const replacement=vk && new MutationObserver(()=>{
    if (!video.isConnected && !rebindTimer) {
      cue?.remove();
      rebindTimer=setTimeout(rebind,50);
    }
  });
  function detach() {
    if (!video) return;
    stopCaptions();
    cue?.remove();
    cue=null;
    stopAds();
    video.removeEventListener("loadedmetadata",newClip);
    video.removeEventListener("toggle",ensure);
    video.removeEventListener("timeupdate",ensure);
    if (video.matches(":popover-open")) video.hidePopover();
    video.removeAttribute("popover");
    video.removeAttribute(marker);
    video=null;
  }
  function ensure() {
    // Moving the same video to another player container closes its popover.
    if (!video?.isConnected) return;
    checkAd();
    if (video.matches(":popover-open")) return;
    video.setAttribute(marker,"");
    video.setAttribute("popover","manual");
    video.showPopover();
    if (supportsCC) renderCue();
  }
  function show(v) {
    if (video!==v) {
      detach();
      video=v;
      if (youtube || rutube || vk) video.addEventListener("loadedmetadata",newClip);
      video.addEventListener("toggle",ensure);
      video.addEventListener("timeupdate",ensure);
    }
    ensure();
  }
  function playing(e) {
    const v=e.target;
    if (!(v instanceof HTMLVideoElement) || !v.videoWidth) return;
    if (v===video) { ensure(); return; }
    if (v.hasAttribute("popover")) return;
    if (vk && vkSpot(video) && v===vkContent(video)) { show(v); return; }
    if (video.isConnected && video.matches(mainPlayer) && !v.matches(mainPlayer) && !adPlayer(v)) return;
    if (!video.isConnected || video.ended || video.paused || v.matches(mainPlayer) || adPlayer(v)) show(v);
  }
  function close() {
    if (replacement) replacement.disconnect();
    clearTimeout(rebindTimer);
    bind(null);
    window.removeEventListener("pagehide",close);
    restoreSound();
    detach();
    const i=document.adoptedStyleSheets.indexOf(sheet);
    if (i>=0) document.adoptedStyleSheets.splice(i,1);
    delete window[name];
  }
  try {
    bind(initial.getRootNode());
    show(initial);
    if (!initial.matches(":popover-open")) {close();return 0;}
  } catch {close();return 0;}
  if (replacement) replacement.observe(document,{subtree:true,childList:true});
  window.addEventListener("pagehide",close);
  window[name] = {close, skipPoint, control(action,fraction){
    if (!video.isConnected) return false;
    const ad=adPlayer(video);
    if (ad) quietAd();
    const audio=sound || video;
    const ranges=video.seekable;
    const start=ranges.length ? ranges.start(0) : 0;
    const end=ranges.length ? ranges.end(ranges.length-1) : 0;
    const canSeek=!ad && Number.isFinite(end-start) && end>start;
    switch(action) {
      case "captions": {
        const button=ccButton();
        if (!button) return false;
        button.click();
        trackCaptions();
        renderCue();
        break;
      }
      case "pause": if (video.paused) video.play().catch(()=>{}); else video.pause(); break;
      case "seek": case "back": case "next": {
        if (!canSeek) return false;
        const target=action==="seek" ? start+fraction*(end-start)
          : video.currentTime+(action==="next"?10:-10);
        if (!Number.isFinite(target)) return false;
        video.currentTime=Math.max(start,Math.min(end,target));
        break;
      }
      case "quieter": case "louder":
        if (audio.volume>0) lastVolume=audio.volume;
        audio.muted=false;
        audio.volume=Math.min(100,Math.max(0,Math.round(audio.volume*100)+(action==="louder" ? 10 : -10)))/100;break;
      case "mute":
        if (audio.volume===0) {
          audio.volume=lastVolume;
          audio.muted=false;
        } else audio.muted=!audio.muted;
        break;
    }
    if (sound && ad) applyLevel(video);
    if (vk) trackCaptions();
    if (rutube) {
      trackCaptions();
      // Removing the last cue while paused may not fire cuechange in WebView2.
      if (cue && !captionTrack?.activeCues?.length) renderCue();
    }
    const cc=rutube || vk ? captionToggle : ccButton();
    const flags=Math.round(audio.volume*100) + (video.paused ? 256 : 0) + (audio.muted ? 512 : 0)
      + (ad ? 1024 : 0) + (skipButtons(ad).length ? 2048 : 0)
      + (supportsCC ? 4096 : 0) + (cc ? 8192 : 0) + (ccEnabled(cc) ? 16384 : 0);
    const progress=canSeek ? Math.max(0,Math.min(1,(video.currentTime-start)/(end-start))) : null;
    return [flags,progress,start,end];
  }};
  return Math.round(1000*initial.videoWidth/initial.videoHeight);
})
