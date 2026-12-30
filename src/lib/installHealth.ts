import type {BrokenInstall,ScanCompleteness} from "../types";

export type DiagnosticSource={
  name:string;view:string;observed:number;invalid_rows?:number[];stop:{at:number;reason:string}|null;
};
export type InstallHealth={
  backup_requires_admin?:boolean;
  batch:number;items:BrokenInstall[];retry:number[];rules_unavailable:boolean;
  completeness:ScanCompleteness;pending:boolean;sources:DiagnosticSource[];
  products:{
    code:string;hidden:boolean;conflict:boolean;action:number|null;
    sources:(boolean|null)[];reasons:string[];
    records:{name:string;key:string;source:string;location:string;exists:boolean|null}[];
  }[];
};
