import { mount } from "svelte";
import "./app.css";
import Shop from "./Shop.svelte";
import Warehouse from "./Warehouse.svelte";

const target = document.getElementById("app");
if (target) mount(location.hash === "#warehouse" ? Warehouse : Shop, { target });
window.addEventListener("hashchange", () => location.reload());
