const el = id => document.getElementById(id);
const params = new URLSearchParams(location.search);
const mode = params.get("mode");
const requested = ["webgpu","webgl"].includes(params.get("backend")) ? params.get("backend") : null;
const chosen = params.get("species") || "English Oak";
const preset = params.get("shader") || "";
const number = params.get("seed");
const initialSeed = /^\d+$/.test(number) && Number(number)<=4294967295 ? Number(number) : undefined;
const detail = ["0","1","2"].includes(params.get("lod")) ? Number(params.get("lod")) : 1;
const loading = el("loading");
const canvas = el("treegen");
let backend, engine, timer, ready = false;
function note(text, progress) {
  el("state").textContent = text;
  el("progress").value = progress;
}
function report(error) {
  clearTimeout(timer);
  console.error(error);
  loading.hidden = false;
  el("recovery").hidden = false;
  el("quick").hidden = true;
  el("progress").hidden = true;
  el("state").textContent = backend==="webgpu"
    ? "The WebGPU editor could not start. Try WebGL 2 or open the plant viewer."
    : engine
    ? "The 3D editor could not start. Open the plant viewer to explore and export models."
    : "The WebAssembly download failed. Refresh this page to try again.";
}

async function supportsWebGPU() {
  if (!isSecureContext || !navigator.gpu) return false;
  let timeout;
  try {
    // A browser can expose navigator.gpu while denying adapters. Match
    // Bevy's preference without allocating a second device or claiming its canvas.
    if (!document.createElement("canvas").getContext("webgpu")) return false;
    const adapter = await Promise.race([
      navigator.gpu.requestAdapter({powerPreference:"high-performance"}),
      new Promise(resolve=>{timeout=setTimeout(()=>resolve(null),3500)})
    ]);
    return !!adapter && adapter.limits.maxTextureDimension2D>=1976;
  } catch {
    return false;
  } finally {
    clearTimeout(timeout);
  }
}

function supportsWebGL() {
  try {
    const probe=document.createElement("canvas").getContext("webgl2");
    const capable=!!probe && probe.getParameter(probe.MAX_TEXTURE_SIZE)>=1976;
    probe?.getExtension("WEBGL_lose_context")?.loseContext();
    return capable;
  } catch {
    return false;
  }
}

async function loadEngine(backend) {
  const lightweight=backend==="compact";
  const prefix=backend==="webgpu" ? "./gpu/" : "./";
  const label=lightweight ? "plant viewer" : backend==="webgpu" ? "WebGPU editor" : "WebGL 2 editor";
  const [api,response]=await Promise.all([
    import(prefix+(lightweight ? "treegen_web.js" : "treegen.js")),
    fetch(prefix+(lightweight ? "viewer.bin" : "engine.bin"))
  ]);
  if (!response.ok) throw Error("Missing WASM payload");
  const length = Number(response.headers.get("content-length")) || 0;
  let bytes = 0;
  const stream = response.body.pipeThrough(new TransformStream({
    transform(chunk, ctrl) {
      bytes += chunk.length;
      note("Loading the "+ label + " · " + (bytes / 1048576).toFixed(1) + " MB",
        length ? 85 * bytes / length : Math.min(80,bytes/120000));
      ctrl.enqueue(chunk);
    },
    flush() {note("Preparing the plant catalog…", 90);}
  })).pipeThrough(new DecompressionStream("gzip"));
  // Compile as the response decompresses. This avoids a second full-size buffer.
  const data = new Response(stream,{headers:{"Content-Type":"application/wasm"}});
  await api.default({module_or_path:data});
  return api;
}

// Keep the full catalog searchable without building thousands of DOM nodes.
function catalogPicker(items, current, pick) {
  const dialog=el("picker"), query=el("query"), results=el("results");
  const fold=text=>text.normalize("NFD").replace(/\p{Mark}/gu,"").toLowerCase();
  const entries=items.map((row,i)=>({i, words:fold(row.join(" "))}));
  const pageSize=24;
  let matches=entries, first=0;

  function showPage() {
    results.replaceChildren();
    if(!matches.length) results.textContent="No matches. Try another name or type.";
    for(const {i} of matches.slice(first,first+pageSize)) {
      const [name,latin,kind]=items[i];
      const item=document.createElement("button");
      const sub=document.createElement("small");
      sub.textContent=latin || kind;
      item.append(name,sub);
      if(i===current()) item.setAttribute("aria-current","true");
      item.onclick=()=>{dialog.close();pick(i)};
      results.append(item);
    }
    const end=Math.min(first+pageSize,matches.length);
    el("range").textContent=matches.length
      ? (first+1)+"–"+end+" of "+matches.length.toLocaleString() : "0 results";
    el("previous").disabled=!first;
    el("next").disabled=end===matches.length;
    results.scrollTop=0;
  }
  el("species").onclick=()=>{
    query.value="";
    matches=entries;
    first=Math.floor(current()/pageSize)*pageSize;
    showPage();
    dialog.showModal();
    results.querySelector("[aria-current]")?.scrollIntoView({block:"nearest"});
    query.focus();
  };
  el("close-picker").onclick=()=>dialog.close();
  el("next").onclick=()=>{first+=pageSize;showPage()};
  el("previous").onclick=()=>{first-=pageSize;showPage()};
  query.oninput=()=>{
    const terms=fold(query.value.trim()).split(/\s+/);
    matches=entries.filter(({words})=>terms.every(t=>words.includes(t)));
    first=0;
    showPage();
  };
  query.onkeydown=e=>{
    if(e.isComposing)return;
    if(e.key==="Enter"){e.preventDefault();results.firstElementChild?.click();}
    if(e.key==="ArrowDown"){e.preventDefault();results.firstElementChild?.focus();}
  };
  results.onkeydown=e=>{
    if(e.key==="ArrowDown"){e.preventDefault();e.target.nextElementSibling?.focus();}
    if(e.key==="ArrowUp"){e.preventDefault();(e.target.previousElementSibling||query).focus();}
  };
}

function viewer() {
  el("editor").hidden=true;
  el("compact").hidden=false;
  const level=el("level"), style=el("style"), seed=el("seed");
  const age=el("age"), site=el("site");
  if(params.has("age"))age.value=params.get("age");
  if([...site.options].some(o=>o.value===params.get("site")))site.value=params.get("site");
  const items=JSON.parse(engine.species());
  for(const [key,name] of JSON.parse(engine.styles())) style.add(new Option(name,key));
  let selected=Math.max(0,items.findIndex(([name])=>name.toLowerCase()===chosen.toLowerCase()));
  if(initialSeed!==undefined)seed.value=initialSeed;
  if([...style.options].some(option=>option.value===preset))style.value=preset;
  level.value=detail;
  const view=el("view");
  let specimen, draft, recipe, yaw=.45, pitch=.16, zoom=1, active, frame, zoomTimer;

  // The WASM renderer returns straight-alpha RGBA. Keep the background, labels
  // and controls entirely in CSS so the exported preview is transparent.
  function render(source,target,size) {
    const pixels=source.rgba_zoom(size,yaw,pitch,zoom);
    if(target.width!==size||target.height!==size)target.width=target.height=size;
    const bytes=new Uint8ClampedArray(pixels.buffer,pixels.byteOffset,pixels.length);
    target.getContext("2d").putImageData(new ImageData(bytes,size,size),0,0);
  }
  function paint() {
    const moving=active || zoomTimer;
    if(moving && !draft && level.value!=="2" && specimen.triangles()>70000)draft=new engine.Specimen(recipe,2);
    const size=moving?360:Math.min(1024,Math.max(512,Math.ceil(view.clientWidth*devicePixelRatio)));
    render(moving && draft ? draft : specimen,view,size);
  }
  function repaint() {cancelAnimationFrame(frame);frame=requestAnimationFrame(paint);}
  function magnify(factor, scrolling=false) {
    zoom=Math.min(4,Math.max(.5,zoom*factor));
    el("minus").disabled=zoom<=.5;
    el("plus").disabled=zoom>=4;
    clearTimeout(zoomTimer);
    zoomTimer=undefined;
    if(scrolling)zoomTimer=setTimeout(()=>{zoomTimer=undefined;repaint()},130);
    repaint();
  }
  function fit() {
    yaw=.45;pitch=.16;
    magnify(1/zoom);
  }
  function generate() {
    const [name,latin,kind]=items[selected];
    const args={species:name,seed:Number(seed.value)>>>0};
    seed.value=args.seed;
    const link=new URLSearchParams({species:name,seed:seed.value,lod:level.value});
    if(requested)link.set("backend",requested);
    el("growth").hidden=kind!=="tree";
    if(kind==="tree") {
      const years=Math.max(0,Math.min(500,Math.round(Number(age.value)||0)));
      age.value=years||"";
      if(years) {
        args.age=years;
        args.site=site.value;
        link.set("age",years);
        link.set("site",site.value);
      }
    }
    if(style.value)link.set("shader",style.value);
    el("full").href="?mode=editor&"+link;
    el("graph").href="?mode=editor&view=shader&"+link;
    if(mode==="compact")history.replaceState(null,"","?mode=compact&"+link);
    if(style.value)args.shader=style.value;
    draft?.free();
    draft=undefined;
    specimen?.free();
    recipe=JSON.stringify(args);
    specimen=new engine.Specimen(recipe,Number(level.value));
    el("name").textContent=el("species-name").textContent=name;
    el("latin").textContent=latin||kind;
    el("stats").textContent=specimen.triangles().toLocaleString()+" triangles";
    paint();
  }
  catalogPicker(items,()=>selected,i=>{selected=i;generate()});
  site.onchange=()=>{if(!Number(age.value))age.value=35;generate()};
  for(const control of [seed,level,style,age])control.onchange=generate;
  el("random").onclick=()=>{seed.value=Math.floor(Math.random()*1e6);generate()};
  el("minus").onclick=()=>magnify(.8);
  el("plus").onclick=()=>magnify(1.25);
  el("fit").onclick=fit;
  view.addEventListener("wheel",e=>{
    if(e.ctrlKey||e.metaKey)return;
    e.preventDefault();
    const dy=e.deltaY*(e.deltaMode===0?1:32);
    magnify(Math.exp(-Math.max(-200,Math.min(200,dy))*.0025),true);
  },{passive:false});
  view.onpointerdown=e=>{
    if(active||e.button!==0)return;
    view.setPointerCapture(e.pointerId);
    active=e;
  };
  view.onpointermove=e=>{
    if(active?.pointerId!==e.pointerId)return;
    yaw-=.012*(e.clientX-active.clientX);
    pitch=Math.max(-1.4,Math.min(1.4,pitch+.012*(e.clientY-active.clientY)));
    active=e;
    repaint();
  };
  view.onlostpointercapture=e=>{
    if(active?.pointerId===e.pointerId){active=null;repaint();}
  };
  view.onkeydown=e=>{
    if(!["ArrowLeft","ArrowRight","ArrowUp","ArrowDown"].includes(e.key))return;
    e.preventDefault();
    yaw+=e.key==="ArrowLeft"?.15:e.key==="ArrowRight"?-.15:0;
    pitch=Math.max(-1.4,Math.min(1.4,pitch+(e.key==="ArrowUp"?-.15:e.key==="ArrowDown"?.15:0)));
    repaint();
  };
  addEventListener("keydown",e=>{
    if(e.ctrlKey||e.metaKey||e.altKey||el("picker").open||e.target.matches("input, select"))return;
    switch(e.key){
      case "+":case "=":magnify(1.25);break;
      case "-":magnify(.8);break;
      case "f":case "F":fit();break;
      default:return;
    }
    e.preventDefault();
  });
  addEventListener("resize",repaint);
  function download(ext,data,mime,stem=items[selected][0]+"-"+seed.value) {
    const a=document.createElement("a");
    a.href=URL.createObjectURL(new Blob([data],{type:mime}));
    a.download=stem+"."+ext;
    document.body.append(a);a.click();a.remove();
    setTimeout(()=>URL.revokeObjectURL(a.href),30000);
  }
  el("save").onclick=()=>download("json",specimen.recipe(),"application/json");
  el("glb").onclick=()=>download("glb",specimen.glb(),"model/gltf-binary");
  el("png").onclick=()=>{
    const output=document.createElement("canvas");
    const stem=items[selected][0]+"-"+seed.value;
    render(specimen,output,1024);
    output.toBlob(blob=>{if(blob)download("png",blob,"image/png",stem)},"image/png");
  };
  generate();
  ready=true;loading.hidden=true;
}

async function boot() {
  note("Loading botanical editor…",2);
  const compact = mode==="compact" || (!requested && mode!=="editor" && (innerWidth<960 || innerHeight<530));
  const fallback=new URLSearchParams(params);
  fallback.set("mode","compact");
  el("quick").href=el("recover").href="?"+fallback;
  backend="compact";
  if(!compact) {
    el("quick").hidden=false;
    if(requested!=="webgl" && await supportsWebGPU()) {
      backend="webgpu";
      // A failed Winit launch may own the event loop. Retry in a fresh page.
      fallback.set("mode","editor");
      fallback.set("backend","webgl");
      el("retry-gl").href="?"+fallback;
      el("gpu-recovery").hidden=false;
    } else if(supportsWebGL()) {
      backend="webgl";
    } else {
      el("quick").hidden=true;
    }
  }
  canvas.dataset.backend=backend;
  engine=await loadEngine(backend);
  if(backend==="compact"){
    if(!compact) {
      el("why").textContent="This browser is using CPU rendering. The full editor requires WebGPU or WebGL 2.";
      el("full").hidden=el("graph").hidden=true;
    }
    viewer();return;
  }
  const track=["racing","trackside"].includes(params.get("view"));
  note(track?"Preparing the track and baking tree impostors…":"Starting Bevy…",96);
  canvas.oncontextmenu=e=>e.preventDefault();
  addEventListener("keydown",e=>{
    if((e.metaKey||e.ctrlKey)&&["s","f","o","d"].includes(e.key.toLowerCase())) e.preventDefault();
  },{capture:true});
  addEventListener("treegen-ready",()=>{
    ready=true;clearTimeout(timer);loading.hidden=true;canvas.focus({preventScroll:true});
    if(track) el("frame-report").hidden=false;
  },{once:true});
  addEventListener("error",e=>{if(!ready || e.error instanceof WebAssembly.RuntimeError)report(e.error)});
  addEventListener("unhandledrejection",e=>{if(!ready || e.reason instanceof WebAssembly.RuntimeError)report(e.reason)});
  timer=setTimeout(()=>{if(!ready){el("quick").hidden=true;el("recovery").hidden=false;}},16000);
  // Start loading the large, nonessential atlas while Bevy prepares the scene.
  const hint=document.createElement("link");
  hint.rel="preload"; hint.as="fetch"; hint.crossOrigin="anonymous"; hint.href="./assets/specimens.png";
  if (!track) document.head.append(hint);
  engine.launch(chosen,initialSeed,preset,detail,params.get("view")||"",
    params.has("age")?Math.max(0,Number(params.get("age"))):undefined,
    params.has("count")?Math.max(0,Number(params.get("count"))):undefined,params.get("site")||"");
}
boot().catch(report);
