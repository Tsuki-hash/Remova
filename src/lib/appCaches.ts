import type {Processed} from "./spaceMeter";

export type CachePreview={
  backup_requires_admin?:boolean;
  scope:string; profile:string;
  rows:{id:string;kind:string;path:string;bytes:string;reason:string|null}[];
};
export type CacheReport={
  rows:{path:string;status:string;removed:number;verified:boolean;backup:string|null;unverified_backup?:string;
    processed:Processed;history_saved:boolean}[];
};
