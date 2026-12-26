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

it.each([64,256])("indexes immutable path decisions once for %s pending applications",count=>{
  let reads=0;
  const candidates=Array.from({length:count},(_,i)=>"C:\\Temporary\\Vendor-"+i);
  const rules=Object.freeze(new Proxy(["%APPS%\\Ignored",...candidates],{
    get(entries,property,receiver) {
      if(typeof property==="string" && /^\d+$/.test(property)) reads++;
      return Reflect.get(entries,property,receiver) as unknown;
    }
  }));
  for(const candidate of candidates) {
    expect(ignoredPath(candidate,rules)).toBe(true);
    expect(ignoredPath(candidate+"\\Child",rules)).toBe(true);
    expect(ignoredPath(candidate+"-other",rules)).toBe(false);
  }
  expect(reads).toBeLessThanOrEqual((count+1)*2);
  expect(ignoredPath(candidates[0]!,Object.freeze(["C:\\Other"]))).toBe(false);
  const editable=[candidates[0]!];
  expect(ignoredPath(candidates[0]!,editable)).toBe(true);
  editable[0]="C:\\Other";
  expect(ignoredPath(candidates[0]!,editable)).toBe(false);
});
