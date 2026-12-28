// The walkthrough uses only the example rows in the document.
const demo = document.querySelector("#demo");
const phases = [...demo.querySelectorAll("[data-view]")];
const next = demo.querySelector(".next");
let phase = 0;

function showPhase(index) {
  phase = index;
  for (const item of demo.querySelectorAll("[data-phase]")) {
    item.hidden = Number(item.dataset.phase) !== index;
  }
  for (const button of phases) {
    button.setAttribute("aria-pressed", String(Number(button.dataset.view) === index));
  }
}

for (const button of phases) {
  button.addEventListener("click", () => showPhase(Number(button.dataset.view)));
}
next.addEventListener("click", () => showPhase((phase + 1) % phases.length));
demo.querySelector(".phase-controls").hidden = false;

const examples = [...document.querySelectorAll(".case")];
const verify = document.querySelector("#verify");
function showExample(selected) {
  for (const item of examples) {
    const active = item === selected;
    item.querySelector("h3 a").setAttribute("aria-current", String(active));
    item.querySelector("h3 a").setAttribute("aria-expanded", String(active));
    item.querySelector("figure").hidden = !active;
    item.querySelector("p").hidden = !active;
    if (!active) item.querySelector("video")?.pause();
  }
}

// Switch examples in place. Keep old links to individual examples working.
for (const item of examples) {
  item.querySelector("h3 a").addEventListener("click", event => {
    if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    showExample(item);
    const hash = "#" + item.id;
    if (location.hash !== hash) history.replaceState(null, "", hash);
    if (matchMedia("(max-width: 900px)").matches) {
      item.scrollIntoView({ block: "nearest" });
    }
  });
}

const menu = document.querySelector(".menu");
const navigation = document.querySelector("#navigation");
function setMenu(open) {
  menu.setAttribute("aria-expanded", String(open));
  navigation.classList.toggle("open", open);
}
menu.addEventListener("click", () => {
  const open = !navigation.classList.contains("open");
  setMenu(open);
  if (open) navigation.querySelector("a").focus();
});
document.addEventListener("click", event => {
  if (!menu.contains(event.target)) setMenu(false);
});
document.addEventListener("keydown", event => {
  if (event.key === "Escape" && navigation.classList.contains("open")) {
    setMenu(false);
    menu.focus();
  }
});
menu.hidden = false;

function followLink() {
  const target = examples.find(item => "#" + item.id === location.hash);
  if (target) showExample(target);
  if (location.hash === "#verify") verify.open = true;
}

document.querySelector('a[href="#verify"]').addEventListener("click", () => {
  verify.open = true;
});
window.addEventListener("hashchange", followLink);
showExample(examples[0]);
followLink();
document.documentElement.classList.add("enhanced");
