import { createRoot } from "react-dom/client";
import "./overlay.css";
import Strategies from "./Strategies";
import { tr } from "./i18n";
import "./styles.css";

document.documentElement.style.colorScheme = "dark";
createRoot(document.getElementById("root")!).render(
  <main className="ov-wide" style={{height:"100%",width:"80%",margin:"auto",padding:"2vw"}}>
    <small>{tr("Steam browser · Personal calls and notes stay in this browser.", "Navegador da Steam · Calls pessoais e anotações ficam neste navegador.")}</small>
    <Strategies />
  </main>
);
