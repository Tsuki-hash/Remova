import {useState} from "react";

export type CopyReceipt = {
  label:string; version:string; operation:string; saved?:boolean; reason?:unknown; file:string; folder?:string;
};

// Submitted copies outlive a selected preview and even the records tab.
// Only the original session can consume its receipt on an explicit refresh.
export function useMemberCopy(){
  const [copying,setCopying]=useState(false);
  const [receipts,setReceipts]=useState<CopyReceipt[]>([]);
  const clear=(label:string)=>setReceipts(old=>old.filter(item=>item.label!==label));
  const record=(receipt:CopyReceipt)=>setReceipts(old=>[
    receipt,...old.filter(item=>item.label!==receipt.label),
  ]);
  return {copying,setCopying,receipts,clear,record};
}
