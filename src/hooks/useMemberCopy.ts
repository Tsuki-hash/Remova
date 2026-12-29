import {useState} from "react";

export type CopyReceipt = {
  label:string; version:string; review?:string; operation:string; saved?:boolean; reason?:unknown; file:string; folder?:string;
};

// Submitted copies outlive a selected preview and even the records tab.
// Only the original session can consume its receipt on an explicit refresh.
export function useMemberCopy(){
  const [copying,setCopying]=useState(false);
  const [receipts,setReceipts]=useState<CopyReceipt[]>([]);
  const clear=(operation:string)=>setReceipts(old=>old.filter(item=>item.operation!==operation));
  const record=(receipt:CopyReceipt)=>setReceipts(old=>[
    receipt,...old.filter(item=>item.label!==receipt.label ||
      (item.review ?? item.version)!==(receipt.review ?? receipt.version)),
  ]);
  return {copying,setCopying,receipts,clear,record};
}
