import { service, type ServiceId } from "../../services/catalog";
import { FigyMark } from "./FigyMark";

/**
 * A service's mark and name, the same way in all seven headers.
 *
 * Every window had written its own: four drew `FigyMark`, FigyCode drew a
 * text `ƒ`, Claude and Drawing drew spans with their own CSS — and the names
 * were whatever that file happened to say, which is how the app once called
 * one service FigyCode, Figy Harness and "the agent" in three places at once.
 *
 * Both now come from the catalogue, so a rename is one edit and a window
 * cannot disagree with the menu about what it is.
 *
 * Claude Code keeps its own mark and the harness has one drawn for it, and
 * that is consistency rather than an exception to it: the catalogue carries an
 * `image` for the services that have a mark, and this renders whatever the
 * catalogue says. The rule is the same for all seven; only the data differs.
 */
export function ServiceTitle({
  id,
  className = "",
}: {
  id: ServiceId;
  className?: string;
}) {
  const def = service(id);

  return (
    <span className={`flex shrink-0 items-center gap-2 ${className}`}>
      {def.image ? (
        <img
          src={def.image}
          alt=""
          width={16}
          height={16}
          draggable={false}
          className="h-4 w-4 shrink-0 select-none"
        />
      ) : (
        <FigyMark size={16} />
      )}
      <span className="whitespace-nowrap text-[11px] font-semibold text-ft-text">
        {def.name}
      </span>
    </span>
  );
}
