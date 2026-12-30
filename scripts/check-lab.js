// Executed inside the off-screen WKWebView that generates the fixtures. These
// are DOM controls, with no permission to address another document or app.
(() => {
  const results = [];
  const node = name => document.getElementById(name);
  const complete = () => node("result").classList.contains("pass");
  const check = (ok, msg) => { if (!ok) throw Error("Exercise " + (index + 1) + " " + msg); };
  const type = (field, value) => {
    field.setRangeText(value, field.selectionStart, field.selectionEnd, "end");
    field.dispatchEvent(new Event("input", {bubbles: true}));
  };
  const enter = (field) => field.dispatchEvent(new KeyboardEvent("keydown", {
    key: "Enter", bubbles: true, cancelable: true
  }));
  const mouse = (name, event, button=0) => node(name).dispatchEvent(new MouseEvent(event, {
    bubbles: true, cancelable: true, button
  }));
  let index = 0;
  for (const item of lab.catalog()) {
    lab.show(index, 0);
    check(!complete(), "must start unsolved");
    switch (index) {
      case 0: {
        const f=node("field");
        type(f, "错字");
        check(!complete(), "wrong value accepted");
        f.select();
        type(f, "周三上午十点开会");
        break;
      }
      case 1: {
        const f=node("field");
        check(f.value.length > 0 && f.selectionStart === f.selectionEnd, "initial selection");
        f.select();
        type(f, "周五下午见");
        check(f.value === "周五下午见", "previous text remains");
        break;
      }
      case 2: {
        mouse("target", "dblclick");
        const f=node("field");
        check(f && f.selectionEnd === f.value.length && !f.selectionStart, "filename selection");
        type(f,"春游计划");
        check(!complete(), "name committed before Return");
        enter(f);
        check(node("target")?.textContent.includes("春游计划"), "name not updated");
        break;
      }
      case 3: {
        const data = new DataTransfer();
        const drag = (element, name) => element.dispatchEvent(
          new DragEvent(name,{bubbles:true,cancelable:true,dataTransfer:data}));
        drag(node("drop"), "drop");
        check(!complete(), "accepted unrelated drag");
        drag(node("target"), "dragstart");
        drag(node("drop"), "dragover");
        drag(node("drop"), "drop");
        check(!node("target") && node("drop").textContent.includes("1 项"), "archive counts");
        break;
      }
      case 4:
        mouse("target", "contextmenu", 2);
        node("blue").click();
        check(node("target").textContent.includes("蓝色"), "wrong label");
        break;
      case 5: {
        const f=node("target");
        f.focus();
        type(f,"浅水湾");
        check(!complete(), "search submitted before Return");
        enter(f);
        check(node("page").textContent.includes("1 条结果"), "missing result");
        break;
      }
      case 6: {
        const box = node("list");
        check(box.scrollHeight > box.clientHeight, "list is not scrollable");
        box.scrollTop = box.scrollHeight;
        const point = node("target").getBoundingClientRect();
        const shown = document.elementFromPoint(point.left + 5, point.top + 5);
        check(shown === node("target"), "list target hidden");
        node("target").click();
        break;
      }
      case 7:
        node("target").click();
        node("wed").click();
        check(node("page").textContent.includes("周三"), "wrong date");
        break;
      case 8:
        check(node("target").textContent === "复制" && node("result").textContent.includes("手动核对"), "overlay hint");
        node("target").click();
        check(!complete() && node("result").textContent.includes("重试"), "click during teaching");
        break;
      case 9:
        node("tue").click();
        node("fri").click();
        check(!complete() && node("result").textContent.includes("重试"), "correction too late");
        node("reset").click();
        node("fri").click();
        break;
    }
    check(complete() === (index !== 8), "incorrect final state");
    results.push({name:item.name, passed:true, kind:index === 8 ? "no-click warning" : "DOM"});
    index++;
  }
  return results;
})()
