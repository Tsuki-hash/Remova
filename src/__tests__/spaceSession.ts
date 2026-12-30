// The application deliberately retains an uncertain exit for its entire
// session. Each test starts a new session, including its observers and leases.
import {beforeEach} from "vitest";
import {createSpaceSession,space} from "../lib/spaceMeter";

beforeEach(()=>{
  Object.assign(space,createSpaceSession());
});
