import { forwardRef, type ComponentPropsWithoutRef } from "react";
import { cssStyles as css } from "../../styles";
import { ToolGlyph } from "../ToolIcons";

export const SearchBox = forwardRef<HTMLInputElement, ComponentPropsWithoutRef<"input">>(
  function SearchBox({ style, ...props }, ref) {
    return (
      <div className="remova-search-box">
        <ToolGlyph name="search" />
        <input ref={ref} style={{ ...css.input, paddingInlineStart: 40, height: "100%", minWidth: 0, ...style }} {...props} />
      </div>
    );
  },
);
