const said = document.querySelector("#said");
const state = document.querySelector("#state");
const form = document.querySelector("#say");
let socket;
let wait = 1000;

function connect() {
  // The address of the page, with ws: or wss: as it is needed.
  socket = new WebSocket("/room");
  socket.onopen = () => {
    state.textContent = "connected";
    wait = 1000;
  };
  socket.onmessage = (event) => {
    const { by, text } = JSON.parse(event.data);
    const line = document.createElement("li");
    line.textContent = `${by}: ${text}`;
    said.append(line);
  };
  // A WebSocket does not come back by itself. Everybody at the same moment would be too many.
  socket.onclose = (event) => {
    state.textContent = `not connected (${event.code})`;
    setTimeout(connect, wait * (0.5 + Math.random()));
    wait = Math.min(wait * 2, 30_000);
  };
}

form.onsubmit = (event) => {
  event.preventDefault();
  if (socket.readyState !== WebSocket.OPEN) return;
  socket.send(JSON.stringify({ text: form.elements.text.value }));
  form.reset();
};

connect();
