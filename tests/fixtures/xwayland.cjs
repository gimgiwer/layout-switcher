const { app, BrowserWindow } = require("electron");
const { setTimeout: sleep } = require("node:timers/promises");

async function test() {
	const window = new BrowserWindow({ width: 500, height: 300 });
	const page = encodeURIComponent("<textarea>привет</textarea>");
	await window.loadURL(`data:text/html;charset=utf-8,${page}`);
	const view = window.webContents;
	// Delay the editor past the default 150 ms clipboard restore interval.
	view.on("before-input-event", (_, event) => {
		if (event.type === "keyDown" && event.code === "KeyV") {
			Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 360);
		}
	});
	await sleep(600);
	await view.executeJavaScript("document.querySelector('textarea').focus()");
	view.selectAll();
	await sleep(500);
	process.kill(Number(process.argv.at(-1)), "SIGUSR1");
	await sleep(4100);
	const text = await view.executeJavaScript(
		"document.querySelector('textarea').value",
	);
	if (text !== "ghbdtn") throw new Error(`Expected ghbdtn, got ${text}`);
}

app
	.whenReady()
	.then(test)
	.then(
		() => app.exit(0),
		(error) => {
			console.error(error);
			app.exit(1);
		},
	);
