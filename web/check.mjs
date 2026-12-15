// Run with Node 24 or later. This exercises the built modules without a browser.
// The Bevy launch function needs a window and is deliberately not called here.
import { strict as assert } from "node:assert";
import { readFile, writeFile } from "node:fs/promises";
import { crc32, gunzipSync, inflateSync } from "node:zlib";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const root = pathToFileURL(resolve(process.argv[2] || "dist") + "/");
const path = name => new URL(name, root);
async function load(js, payload) {
    const api = await import(path(js));
    const bytes = await readFile(path(payload));
    const wasm = gunzipSync(bytes);
    assert(WebAssembly.validate(wasm));
    const stream = new Response(bytes).body.pipeThrough(new DecompressionStream("gzip"));
    await api.default({module_or_path:new Response(stream,{headers:{"Content-Type":"application/wasm"}})});
    console.log(payload, bytes.length, "compressed bytes,", wasm.length, "bytes of WASM");
    return api;
}
if (!process.argv.includes("--viewer-only")) {
    for (const [prefix, driver] of [["",/WebGL2RenderingContext/], ["gpu/",/requestAdapter/]]) {
        // A shared Cargo target can replace the first binary on the second
        // build. Verify each package binds its intended browser driver.
        const js=prefix+"treegen.js";
        assert.match(await readFile(path(js),"utf8"),driver,js+" backend binding");
        const bevy=await load(js,prefix+"engine.bin");
        assert.equal(typeof bevy.launch,"function");
    }
    const tiles = await readFile(path("assets/specimens.png"));
    assert.equal(tiles.readUInt32BE(16),1976);
    assert.equal(tiles.readUInt32BE(20),1976);
}
const api = await load("treegen_web.js", "viewer.bin");
const species = JSON.parse(api.species());
const styles = JSON.parse(api.styles());
assert.equal(species.length,1444);
assert.equal(styles.length,9);

// Decode the alpha component of non-interlaced, 8-bit RGBA images. PNG
// predictors use only the same channel on adjacent pixels.
function alphaRange(rows, side) {
    const previous = new Uint8Array(side);
    let lo=255, hi=0, pos=0;
    for (let y=0;y<side;y++) {
        const filter=rows[pos++];
        assert(filter<=4, "unknown PNG filter");
        let left=0, corner=0;
        for (let x=0;x<side;x++,pos+=4) {
            const up=previous[x];
            let prediction=0;
            if (filter===1) prediction=left;
            else if (filter===2) prediction=up;
            else if (filter===3) prediction=(left+up)>>1;
            else if (filter===4) {
                const p=left+up-corner;
                const a=Math.abs(p-left), b=Math.abs(p-up), c=Math.abs(p-corner);
                prediction=a<=b && a<=c ? left : b<=c ? up : corner;
            }
            corner=up;
            left=previous[x]=(rows[pos+3]+prediction)&255;
            lo=Math.min(lo,left);
            hi=Math.max(hi,left);
        }
    }
    return [lo, hi];
}

// Follow the primitive's UVs, material, sampler and image into the BIN chunk.
function checkAlbedo(doc, bin, part) {
    const mat = doc.materials[part.material];
    const leaf = mat.name === "Leaves";
    const binding = mat.pbrMetallicRoughness.baseColorTexture;
    assert(binding, mat.name+" missing albedo");
    assert.equal(binding.texCoord ?? 0, 0);
    const uv = doc.accessors[part.attributes.TEXCOORD_0];
    assert.equal(uv.type, "VEC2");
    assert.equal(uv.componentType, 5126);
    assert.equal(uv.count, doc.accessors[part.attributes.POSITION].count);
    const coords = doc.bufferViews[uv.bufferView];
    assert.equal(coords.target,34962);
    const stride=coords.byteStride ?? 8;
    assert((uv.byteOffset ?? 0)+(uv.count-1)*stride+8<=coords.byteLength);
    let minU=Infinity, maxU=-Infinity, minV=Infinity, maxV=-Infinity;
    for(let i=0; i<uv.count; i++) {
        const offset=coords.byteOffset+(uv.byteOffset ?? 0)+stride*i;
        const u=bin.readFloatLE(offset), v=bin.readFloatLE(offset+4);
        minU=Math.min(minU,u); maxU=Math.max(maxU,u);
        minV=Math.min(minV,v); maxV=Math.max(maxV,v);
    }
    assert.deepEqual([minU,maxU,minV],[0,1,0]);
    if (leaf) {
        assert.equal(maxV,1);
        assert.equal(mat.alphaMode,"MASK");
        assert(Math.abs(mat.alphaCutoff-0.43)<1e-6);
    } else {
        assert(Number.isFinite(maxV) && maxV>0);
        assert.equal(mat.alphaMode ?? "OPAQUE","OPAQUE");
    }
    const texture = doc.textures[binding.index];
    const sampler = doc.samplers[texture.sampler];
    const wrap = leaf ? 33071 : 10497;
    assert.deepEqual([sampler.wrapS, sampler.wrapT], [wrap,wrap], mat.name+" wrap mode");
    const image = doc.images[texture.source];
    assert.equal(image.mimeType, "image/png");
    const view = doc.bufferViews[image.bufferView];
    assert.equal(view.buffer, 0);
    assert.equal(view.target, undefined);
    assert.equal(view.byteOffset % 4,0);
    const png = bin.subarray(view.byteOffset, view.byteOffset + view.byteLength);
    assert.equal(png.length, view.byteLength);
    assert.equal(png.subarray(0,8).toString("hex"), "89504e470d0a1a0a");
    assert.equal(png.toString("ascii",12,16), "IHDR");
    assert.equal(png.readUInt32BE(16), 256);
    assert.equal(png.readUInt32BE(20), 256);
    assert.equal(png[24], 8);
    assert.equal(png[25], 6); // RGBA
    assert.equal(png[28], 0); // non-interlaced
    const chunks = [];
    for (let pos=8; pos<png.length;) {
        const end = pos + 8 + png.readUInt32BE(pos);
        const type = png.toString("ascii", pos+4, pos+8);
        assert.equal(crc32(png.subarray(pos+4,end)), png.readUInt32BE(end), type+" CRC");
        if (type === "IDAT") chunks.push(png.subarray(pos+8,end));
        pos = end + 4;
    }
    assert.equal(png.toString("ascii",png.length-8,png.length-4), "IEND");
    const rows = inflateSync(Buffer.concat(chunks));
    assert.equal(rows.length, 256*(1+256*4), "truncated "+mat.name+" PNG");
    assert.deepEqual(alphaRange(rows,256),leaf ? [0,255] : [255,255],mat.name+" alpha range");
}

function inspect(spec, lod=2, textured=[]) {
    const model = new api.Specimen(JSON.stringify(spec),lod);
    try {
        const recipe = JSON.parse(model.recipe());
        const data = Buffer.from(model.glb());
        assert.equal(data.toString("ascii",0,4),"glTF");
        assert.equal(data.readUInt32LE(4),2);
        assert.equal(data.readUInt32LE(8),data.length);
        assert.equal(data.toString("ascii",16,20),"JSON");
        const end = 20 + data.readUInt32LE(12);
        const doc = JSON.parse(data.toString("utf8",20,end));
        const bin = data.subarray(end+8);
        assert.equal(data.toString("ascii",end+4,end+8),"BIN\0");
        assert.equal(data.readUInt32LE(end),bin.length);
        assert.equal(doc.buffers[0].byteLength,bin.length);
        assert.deepEqual(doc.nodes[0].extras.recipe, recipe);
        const parts = doc.meshes.flatMap(m=>m.primitives);
        const triangles = parts.reduce((sum,p)=>sum+doc.accessors[p.indices].count/3,0);
        assert.equal(triangles,model.triangles());
        assert(triangles>0);
        const bounds = parts.map(p=>doc.accessors[p.attributes.POSITION]);
        const height = Math.max(...bounds.map(b=>b.max[1])) - Math.min(...bounds.map(b=>b.min[1]));
        assert(Number.isFinite(height) && height>0);
        const materials = parts.map(p=>doc.materials[p.material]);
        const expected=parts.filter(p=>textured.includes(doc.materials[p.material].name));
        assert.equal(doc.images?.length ?? 0, expected.length);
        assert.equal(doc.textures?.length ?? 0, expected.length);
        for (const part of parts) {
            const mat=doc.materials[part.material];
            if (expected.includes(part)) checkAlbedo(doc,bin,part);
            else {
                assert.equal(mat.pbrMetallicRoughness.baseColorTexture,undefined);
                assert.equal(mat.alphaMode ?? "OPAQUE","OPAQUE");
            }
        }
        const pixels = model.rgba(384,.45,.16);
        assert.equal(pixels.length,384*384*4);
        assert(pixels.some((n,i)=>i%4===3 && n===255),spec.species+" is blank");
        assert(pixels.some((n,i)=>i%4===3 && n===0),"PNG export needs transparent background");
        return {recipe, triangles, height, pixels, data, parts:materials.map(m=>m.name)};
    } finally {
        model.free();
    }
}

const recipe = {species:"English Oak",seed:42};
const oak = inspect(recipe,1,["Bark","Leaves"]);
assert.equal(oak.recipe.seed,42);
assert.deepEqual(oak.parts,["Bark","Leaves"]);
const replay = new api.Specimen(JSON.stringify(oak.recipe),1);
assert.notDeepEqual(oak.pixels,replay.rgba(384,.9,.16));
assert.deepEqual(oak.pixels,replay.rgba(384,.45,.16));
assert.deepEqual(oak.pixels,replay.rgba_zoom(384,.45,.16,1));
assert.deepEqual(oak.pixels,replay.rgba_zoom(384,.45,.16,NaN));
const closeup=replay.rgba_zoom(384,.45,.16,2);
assert.equal(closeup.length,oak.pixels.length);
assert.notDeepEqual(closeup,oak.pixels);
assert(closeup.some((n,i)=>i%4===3 && n===255),"zoomed oak is blank");
const coverage=pixels=>pixels.reduce((sum,n,i)=>i%4===3?sum+n:sum,0);
assert(coverage(replay.rgba_zoom(384,.45,.16,.5)) < coverage(oak.pixels)*.5,
    "zooming out should reduce the silhouette area");
assert.equal(replay.triangles(),oak.triangles);
replay.free();
const fine=new api.Specimen(JSON.stringify(recipe),0);
const fineTriangles=fine.triangles();
assert(fineTriangles>oak.triangles,"Fine must exceed Balanced geometry");
const fineCloseup=fine.rgba_zoom(384,.45,.16,2);
assert.equal(fineCloseup.length,closeup.length);
assert(fineCloseup.some((n,i)=>i%4===3 && n===255),"Fine zoomed oak is blank");
assert.notDeepEqual(fineCloseup,closeup,"Fine and Balanced render identically");
fine.free();
const plain = inspect({...recipe,barkDetail:0},1,["Leaves"]);
assert.equal(plain.triangles,oak.triangles);
assert.notDeepEqual(plain.pixels,oak.pixels,"bark texture did not change the rendered preview");
assert(oak.pixels.every((n,i)=>i%4!==3 || n===plain.pixels[i]),"bark changed silhouette");
const geometric=inspect({...recipe,leafSource:"geometry"},1,["Bark"]);
assert.equal(geometric.recipe.leafSource,"geometry");
assert.deepEqual(geometric.parts,oak.parts);
assert.notDeepEqual(geometric.pixels,oak.pixels,"leaf fallback did not change the preview");
console.log("English Oak, seed 42,",fineTriangles,"Fine and",oak.triangles,"Balanced triangles,",oak.data.length,"GLB bytes with bark and masked leaves");
if (process.env.SAVE_GLB) await writeFile(process.env.SAVE_GLB,oak.data);

// Growth changes the exported geometry while preserving editable adult dimensions.
const growth = {...recipe,site:"loam",barkDetail:0};
const young = inspect({...growth,age:2},2,["Leaves"]);
const mature = inspect({...growth,age:80},2,["Leaves"]);
assert.equal(young.recipe.height,mature.recipe.height);
assert.equal(young.recipe.age,2);
assert.equal(mature.recipe.age,80);
assert(young.height < mature.height && young.triangles < mature.triangles);
const dry = inspect({...growth,age:80,site:"ridge"},2,["Leaves"]);
assert(dry.height < mature.height);
console.log("Oak height in metres, age 2 and 80 on loam, then age 80 on ridge:",
    ...[young,mature,dry].map(x=>x.height.toFixed(2)));

const grass = inspect({species:"Blue Fescue"});
assert.deepEqual(grass.parts,["Leaves"]);
assert.equal(grass.triangles,51);
assert.equal(inspect({species:"Blue Fescue",blades:12},1).triangles,60);
const plumes = inspect({species:"Pampas Grass"});
assert(plumes.triangles > grass.triangles && plumes.triangles <= 70);
const shrub = inspect({species:"Blue Blossom"},2,["Bark","Leaves"]);
const canes = inspect({species:"Blue Blossom",density:0},2,["Bark"]);
assert.deepEqual(shrub.parts,["Bark","Leaves"]);
assert.deepEqual(canes.parts,["Bark"]);
assert(canes.triangles < shrub.triangles && shrub.triangles <= 500);
console.log("Grass blades, plumes and shrub canes passed.");
for(const [shader] of styles) {
    const model=new api.Specimen(JSON.stringify({...recipe,shader}),2);
    assert(model.triangles()>0);
    const preview=model.rgba(96,.45,.16);
    assert(preview.some(Boolean), shader+" is blank");
    assert.equal(JSON.parse(model.recipe()).shader, shader);
    model.free();
}
assert.throws(()=>new api.Specimen('{"species":"unknown"}',1));
console.log(species.length,"catalog entries,",styles.length,"graph presets, orbit, JSON, GLB and error handling passed.");
if(process.argv.includes("--catalog")){
    for(const [name] of species) {
        const model=new api.Specimen(JSON.stringify({species:name}),2);
        assert(model.triangles()>0,name+" generated an empty mesh");
        model.free();
    }
    console.log("Generated all",species.length,"models at low detail.");
}

if (process.argv.includes("--track")) {
    const page=await readFile(path("performance.html"),"utf8");
    assert(page.includes('href="?route=long"'));
    const routes=[
        {base:"track-",cases:["full","racing","no-trees"],frames:24,warmup:28,step:0.5},
        {base:"track-long-",cases:["racing"],frames:144,warmup:20,step:1}
    ];
    for(const {base,cases,frames,warmup,step} of routes) {
        let reference;
        for(const name of cases) for(const prefix of [base,base+"reverse-"]) for(const build of ["before","after"]) {
            const stem=build+"-"+name+".json";
            const file=prefix+stem;
            assert(page.includes(base+stem) && page.includes(prefix), file+" missing in comparison page");
            const capture=JSON.parse(await readFile(path(file),"utf8"));
            reference??=capture;
            assert.equal(capture.frames,frames);
            assert.equal(capture.warmup_frames,warmup);
            assert.equal(capture.camera.step_metres,step);
            assert.equal(capture.camera.distance_metres,(frames-1)*step);
            for(const key of ["backend","renderer","width","height","present_mode","camera","warmup_frames","frames"])
                assert.deepEqual(capture[key],reference[key],file+" "+key);
            const samples=capture.frame_intervals_ms;
            assert.equal(samples.length,capture.frames);
            assert(samples.every(x=>Number.isFinite(x)&&x>0));
            const mean=samples.reduce((a,b)=>a+b,0)/samples.length;
            assert(Math.abs(capture.mean_frame_ms-mean)<1e-5);
            assert.equal(capture.p95_ms,samples.toSorted((a,b)=>a-b)[Math.ceil(0.95*samples.length)-1]);
            assert.equal(capture.mode,name==="full"?"full":"racing");
            assert.equal(capture.trees_enabled,name!=="no-trees");
            assert.equal(capture.gpu_group_placements,224);
            assert.equal(capture.msaa_samples,name==="full"?4:1);
            assert.equal(capture.gpu_group_mesh_bytes,reference.gpu_group_mesh_bytes);
            if(build==="after")assert(capture.gpu_group_upload_bytes<reference.gpu_group_upload_bytes);
        }
    }
    console.log("Sixteen matched trackside captures, mean and P95 verified.");
}
