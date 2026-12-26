import {expect,it} from "vitest";
import {ignoredPath} from "../lib/ignoreApps";

it("matches quoted, prefixed and relative segments on either side without matching a sibling",()=>{
  const root="C:\\Apps\\Demo";
  for(const spelling of ['"c:\\apps\\DEMO\\ "',"\\\\?\\C:\\Apps\\Demo","C:/Apps//Demo","C:\\Apps\\.\\Old\\..\\Demo"]){
    expect(ignoredPath(spelling,[root])).toBe(true);
    expect(ignoredPath(root+"\\sub",[spelling])).toBe(true);
    expect(ignoredPath(root+"Lite",[spelling])).toBe(false);
  }
});
