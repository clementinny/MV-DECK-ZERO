// The 3D view of the case. Built into app.js, see README.md here.
import * as THREE from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { RoomEnvironment } from "three/addons/environments/RoomEnvironment.js";

const $ = (id) => document.getElementById(id);
const query = new URLSearchParams(location.search);
const base = document.currentScript?.src ?? location.href;

const renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true, preserveDrawingBuffer: query.has("shot") });
renderer.toneMapping = THREE.NeutralToneMapping;
renderer.toneMappingExposure = 1;
renderer.shadowMap.enabled = true;
renderer.shadowMap.type = THREE.PCFSoftShadowMap;
$("stage").append(renderer.domElement);

const scene = new THREE.Scene();
const pmrem = new THREE.PMREMGenerator(renderer);
scene.environment = pmrem.fromScene(new RoomEnvironment(), 0.03).texture;
scene.environmentIntensity = 0.42;
const camera = new THREE.PerspectiveCamera(28, 1, 10, 5000);
const orbit = new OrbitControls(camera, renderer.domElement);
orbit.enableDamping = true;
orbit.minDistance = 180;
orbit.maxDistance = 1500;

const sun = new THREE.DirectionalLight(0xffffff, 2);
sun.position.set(-260, 420, 380);
sun.castShadow = true;
sun.shadow.mapSize.set(2048, 2048);
Object.assign(sun.shadow.camera, { left: -260, right: 260, top: 260, bottom: -260, near: 50, far: 1200 });
sun.shadow.bias = -0.0008;
sun.shadow.normalBias = 0.6;
scene.add(sun);
const rim = new THREE.DirectionalLight(0x35d6ff, 1.6);
rim.position.set(420, 120, -300);
const warm = new THREE.DirectionalLight(0xff2f86, 0.35);
warm.position.set(-420, 60, -220);
const behind = new THREE.DirectionalLight(0xffffff, 1.9);
behind.position.set(160, 300, -420);
scene.add(rim, warm, behind);

// The model stands on its long side: x to the right, z up, and its front
// looks towards smaller y.
const deck = new THREE.Group();
deck.rotation.x = -Math.PI / 2;
deck.position.y = -78;
scene.add(deck);

// ---- The running lights, as in protocol/src/lights.rs.
const COUNT = 48;
const PALETTE = [[0, 230, 255], [30, 70, 255], [255, 0, 110], [140, 20, 255]];
const lamps = new Array(COUNT);
const fromTop = (k) => { const d = (k + COUNT - 7) % COUNT; return d > 24 ? COUNT - d : d; };
function lamp(k, ms) {
  if (ms < 1600) {
    const behind = (ms * 25) / 1600 - fromTop(k);
    return [PALETTE[0], behind < 0 ? 0 : Math.max(60, 255 - (behind * 195) / 6) / 255];
  }
  if (ms < 2500) return [PALETTE[2], (1 - (ms - 1600) / 900) ** 2];
  const t = ((ms - 2500) / 64) % COUNT;
  const behind = (t + 7 + COUNT - k) % COUNT;
  const part = behind % 12;
  return [PALETTE[Math.floor(behind / 12) % 4], Math.max(0, 1 - part / 9) ** 2];
}

// ---- Loading.
const parts = [];
const screens = ["home", "spectrum", "supply", "radio", "timeline", "camera", "lights"];
const textures = new Map();
const display = new THREE.Mesh(
  new THREE.PlaneGeometry(156, 91.4),
  new THREE.MeshBasicMaterial({ color: 0x050607, toneMapped: false }),
);
display.rotation.x = Math.PI / 2;
display.position.set(0, 3.4, 77);
display.userData = { n: "7 inch touchscreen, running the real application", l: 1 };
deck.add(display);
let shown = 0;
function showScreen(k) {
  shown = (k + screens.length) % screens.length;
  const name = screens[shown];
  if (!textures.has(name)) {
    textures.set(name, new Promise((ok) => new THREE.TextureLoader().load(new URL(`3d/${name}.webp`, root).href, (t) => {
      t.colorSpace = THREE.SRGBColorSpace;
      t.anisotropy = 8;
      ok(t);
    })));
  }
  const now = shown;
  return textures.get(name).then((t) => {
    if (now !== shown) return;
    display.material.map = t;
    display.material.color.set(0xffffff);
    display.material.needsUpdate = true;
  });
}
const root = new URL(base.includes("/3d/") ? "../" : "./", base);

async function load() {
  const answer = await fetch(new URL("3d/model.bin", root));
  if (!answer.ok) throw new Error(answer.status);
  let bytes = new Uint8Array(await answer.arrayBuffer());
  // Some servers unpack it on the way.
  if (bytes[0] === 0x1f && bytes[1] === 0x8b) {
    const flat = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip"));
    bytes = new Uint8Array(await new Response(flat).arrayBuffer());
  }
  const length = new DataView(bytes.buffer).getUint32(0, true);
  const list = JSON.parse(new TextDecoder().decode(bytes.subarray(4, 4 + length)));
  const at = 4 + length;
  for (const p of list) {
    const g = new THREE.BufferGeometry();
    const raw = new Int16Array(bytes.buffer, at + p.o, p.v * 3);
    const position = new Float32Array(raw.length);
    for (let i = 0; i < raw.length; i++) position[i] = raw[i] / 100;
    g.setAttribute("position", new THREE.BufferAttribute(position, 3));
    g.setIndex(new THREE.BufferAttribute(new (p.w ? Uint32Array : Uint16Array)(bytes.buffer, at + p.j, p.i), 1));
    g.computeVertexNormals();
    g.computeBoundingBox();
    const color = new THREE.Color(...p.c);
    const metal = /socket|SMA|BNC|port|Power button|Forced|screw|Thumb|Heat sink|RF box|terminator/i.test(p.n) && !/4 mm/.test(p.n);
    const accent = /^(Accent line|Core rings)$/.test(p.n);
    const m = new THREE.MeshStandardMaterial({
      color,
      metalness: metal ? 0.85 : 0.08,
      roughness: metal ? 0.32 : 0.52,
      emissive: accent ? color : 0x000000,
      emissiveIntensity: accent ? 0.45 : 0,
    });
    // Black plastic needs some light to show its edges.
    if (!metal && !accent && Math.max(...p.c) < 0.035) m.color.setRGB(0.028, 0.031, 0.038);
    const mesh = new THREE.Mesh(g, m);
    mesh.castShadow = mesh.receiveShadow = !accent && p.light === undefined;
    mesh.userData = p;
    if (p.light !== undefined) {
      lamps[p.light] = mesh;
      // They shine by themselves.
      mesh.material = new THREE.MeshBasicMaterial({ toneMapped: false });
    }
    // Where a part goes when the deck is taken apart: the front forwards,
    // the back backwards, the inside by its depth.
    const middle = g.boundingBox.getCenter(new THREE.Vector3());
    // Lettering goes with the part it sits on.
    if (p.m) middle.y = p.m;
    p.far = p.l === 1 ? -150 - (18 - middle.y) * 4 : p.l === 3 ? 140 + (middle.y - 70) * 3 : p.l === 2 ? (middle.y - 46) * 2.4 - 20 : 0;
    parts.push(mesh);
    deck.add(mesh);
  }
}

// ---- Views and taking apart.
const VIEWS = {
  front: [-235, 165, 570],
  back: [310, 210, -590],
  top: [-60, 640, 330],
  straight: [0, 24, 640],
};
let goal = null;
function look(name, now) {
  const v = new THREE.Vector3(...VIEWS[name]);
  // A narrow screen needs more distance.
  v.multiplyScalar(Math.max(1, 1.45 / camera.aspect));
  if (now) camera.position.copy(v);
  else goal = v;
  orbit.target.set(-6, 24, 0);
}
let open = 0;
let wanted = 0;
function apart(x) {
  for (const m of [...parts, display]) {
    const far = m === display ? -150 - 14 * 4 : m.userData.far;
    m.position.y = (m === display ? 3.4 : 0) + far * x;
  }
}
let inside = false;
function openFront(on) {
  inside = on;
  for (const m of [...parts, display]) if (m.userData.l === 1) m.visible = !on;
  $("inside").setAttribute("aria-pressed", on);
}

// ---- Pointing at a part.
const ray = new THREE.Raycaster();
let marked = null;
function pick(e) {
  const r = renderer.domElement.getBoundingClientRect();
  const at = new THREE.Vector2(((e.clientX - r.left) / r.width) * 2 - 1, 1 - ((e.clientY - r.top) / r.height) * 2);
  ray.setFromCamera(at, camera);
  return ray.intersectObjects([...parts, display].filter((m) => m.visible), false)[0]?.object ?? null;
}
function mark(m) {
  if (marked && marked !== display && marked.userData.light === undefined) {
    marked.material.emissive.copy(marked.userData.n === "Accent line" ? marked.material.color : new THREE.Color(0));
    marked.material.emissiveIntensity = marked.userData.n === "Accent line" ? 0.45 : 0;
  }
  marked = m;
  $("name").textContent = m ? m.userData.n : "";
  if (m && m !== display && m.userData.light === undefined) {
    m.material.emissive.set(0x00c8e6);
    m.material.emissiveIntensity = 0.35;
  }
}
let down = null;
renderer.domElement.addEventListener("pointerdown", (e) => { down = [e.clientX, e.clientY]; goal = null; $("hint").hidden = true; });
renderer.domElement.addEventListener("pointerup", (e) => {
  if (!down || Math.hypot(e.clientX - down[0], e.clientY - down[1]) > 6) return;
  const m = pick(e);
  if (m === display) showScreen(shown + 1);
  mark(m);
});
renderer.domElement.addEventListener("pointermove", (e) => {
  if (e.pointerType === "mouse" && !e.buttons) mark(pick(e));
});

for (const name of ["front", "back", "top"]) $(name).onclick = () => look(name);
$("inside").onclick = () => openFront(!inside);
$("apart").oninput = (e) => { wanted = e.target.value / 100; };
$("screen").onclick = () => showScreen(shown + 1);
let started = performance.now();
$("lights").onclick = () => { started = performance.now(); };

function size() {
  const { clientWidth: w, clientHeight: h } = $("stage");
  renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
  renderer.setSize(w, h, false);
  camera.aspect = w / h;
  camera.updateProjectionMatrix();
}
addEventListener("resize", size);

const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
function frame(now) {
  if (goal) {
    camera.position.lerp(goal, calm ? 1 : 0.09);
    if (camera.position.distanceTo(goal) < 1) goal = null;
  }
  open += (wanted - open) * (calm ? 1 : 0.14);
  if (Math.abs(wanted - open) > 0.0005) apart(open);
  const ms = query.has("ms") ? +query.get("ms") : calm ? 2500 : now - started;
  lamps.forEach((m, k) => {
    const [c, level] = lamp(k, ms);
    // The eye sees half the light as much more than half.
    const seen = 0.07 + 0.93 * level ** 0.45;
    m.material.color.setRGB((c[0] / 255) * seen, (c[1] / 255) * seen, (c[2] / 255) * seen, THREE.SRGBColorSpace);
  });
  orbit.update();
  renderer.render(scene, camera);
  requestAnimationFrame(frame);
}

size();
look(query.get("view") in VIEWS ? query.get("view") : "front", true);
Promise.all([load(), showScreen(Math.max(0, screens.indexOf(query.get("screen"))))])
  .then(() => {
    $("wait").hidden = true;
    if (query.has("inside")) openFront(true);
    if (query.has("apart")) { wanted = open = +query.get("apart") / 100; apart(open); }
    if (query.has("shot")) document.body.classList.add("shot");
    size();
    started = performance.now();
    requestAnimationFrame(frame);
    setTimeout(() => { document.body.dataset.ready = "1"; }, 400);
  })
  .catch((e) => { $("wait").textContent = `The model could not be loaded (${e.message}).`; });
